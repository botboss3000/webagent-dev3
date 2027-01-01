// The sidebar's agent rows: star, starred-only filter, keyboard reorder, new chat and the
// archived group, each saved to /api/v3/user/agent-sidebar with the revision it read.

import test from 'node:test';
import assert from 'node:assert/strict';
import { createServer } from 'node:http';
import { readFile } from 'node:fs/promises';
import { fileURLToPath } from 'node:url';
import path from 'node:path';

const WEB = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
const { chromium } = await import(process.env.PLAYWRIGHT_MODULE || 'playwright');
const TYPES = { '.html': 'text/html', '.css': 'text/css', '.js': 'text/javascript', '.mjs': 'text/javascript', '.json': 'application/json', '.svg': 'image/svg+xml' };
const ACTIVE = [{ id: 'alpha', name: 'Alpha', short_name: 'alpha-bcdfgh', status: 'active', is_owner: true, revision: 3 }, { id: 'beta', name: 'Beta', status: 'active', is_owner: false, revision: 7 }, { id: 'gamma', name: 'Gamma', status: 'active', is_owner: false, revision: 1 }];
const ARCHIVED = [{ id: 'old', name: 'Old One', status: 'archived' }];

let saved;
let puts;
let sessions;
let writes = [];
const CHATS = [{ id: 's1', agent_id: 'beta', metadata_revision: 2 }, { id: 's2', agent_id: 'beta', metadata_revision: 5, main_chat: true }, { id: 's3', agent_id: 'gamma', metadata_revision: 1 }];
const server = createServer(async (request, response) => {
  const url = new URL(request.url, 'http://127.0.0.1');
  const json = (status, body) => { response.writeHead(status, { 'content-type': 'application/json', 'cache-control': 'no-store' }); response.end(JSON.stringify(body)); };
  const body = async () => { let text = ''; for await (const chunk of request) text += chunk; return JSON.parse(text || '{}'); };
  if (url.pathname === '/api/v3/auth/setup-status') return json(200, { initialized: true });
  if (url.pathname === '/api/v3/auth/me') return json(200, { is_admin: false, user_id: 'fixture', csrf_token: 'fixture' });
  if (url.pathname === '/api/v3/models/agents') return json(200, { agents: url.searchParams.get('archived') === 'true' ? [...ACTIVE, ...ARCHIVED] : ACTIVE });
  if (url.pathname === '/api/v3/user/agent-sidebar' && request.method === 'GET') return json(200, saved);
  if (url.pathname === '/api/v3/user/agent-sidebar' && request.method === 'PUT') {
    const next = await body();
    puts.push({ ...next, csrf: request.headers['x-csrf-token'] });
    if (next.expected_revision !== saved.revision) return json(409, { error: 'Agent sidebar changed; reload before saving' });
    saved = { order: next.order, starred: next.starred, archived: next.archived || [], shelf_shown: next.shelf_shown || [], shelf_hidden: next.shelf_hidden || [], hide_unstarred: next.hide_unstarred, revision: saved.revision + 1, configured: true };
    return json(200, saved);
  }
  if (url.pathname === '/api/v3/sessions/stats') return json(200, { sessions: CHATS, next_offset: null });
  if (/^\/api\/v3\/(sessions\/[^/]+\/archive|models\/agents\/[^/]+\/identity)$/.test(url.pathname)) {
    const next = await body();
    writes.push({ path: url.pathname, method: request.method, body: next });
    if (url.pathname.endsWith('/identity')) {
      const agent = ACTIVE.find((item) => item.id === url.pathname.split('/')[5]);
      agent.name = next.name;
      return json(200, agent);
    }
    return json(200, { session: { metadata_revision: next.expected_revision + 1, status: 'archived' } });
  }
  if (url.pathname === '/api/v3/sessions' && request.method === 'POST') {
    const next = await body();
    sessions.push(next);
    return json(200, { id: 'new-' + next.agent_id, agent_id: next.agent_id, title: 'New chat' });
  }
  if (/^\/api\/v3\/embed\/[^/]+\/descriptor$/.test(url.pathname)) {
    const id = url.pathname.split('/')[4];
    return json(200, { agent: { id, name: id }, config: {}, triggers: { revision: 1, routing: 'open_chat', rules: [{ id: 'page-click', event: 'page_click', mode: 'suggest', text: 'template', template: 'Seen a click', lifetime: 'visit', match: { on: 'click', selector: 'body' } }] }, widget: {}, web_chat: {} });
  }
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

const names = (page) => page.$$eval('#nav-group-agent-management .nav-agent-row .nav-label', (nodes) => nodes.map((node) => node.textContent));
const row = (page, id) => page.locator(`#sidebar-nav .nav-agent-row[data-agent-id="${id}"]`);

for (const viewport of [{ name: 'desktop', width: 1280, height: 900, touch: false }, { name: 'phone', width: 390, height: 844, touch: true }]) {
  test(`agent rows star, filter, reorder and start chats (${viewport.name})`, async () => {
    saved = { order: ['gamma', 'alpha'], starred: ['gamma'], shelf_hidden: ['alpha'], hide_unstarred: false, revision: 4, configured: true };
    puts = [];
    sessions = [];
    const context = await browser.newContext({ viewport: { width: viewport.width, height: viewport.height }, hasTouch: viewport.touch, isMobile: viewport.touch });
    const page = await context.newPage();
    // A suggestion an earlier page rule saved must not come back as a bubble.
    await page.addInitScript(() => localStorage.setItem('webagent.widget.suggestions.kept:app:shared_default', JSON.stringify([{ id: 'old', text: 'Old suggestion', data: {}, mode: 'suggest', lifetime: 'days', at: Date.now(), expires: Date.now() + 86400000 }])));
    page.setDefaultTimeout(8000);
    const errors = [];
    page.on('pageerror', (error) => errors.push(error.message));
    await page.goto(`http://127.0.0.1:${server.address().port}/web/index.html#/sessions`);
    await page.waitForFunction(() => !document.body.classList.contains('is-booting'));
    await page.waitForSelector('#sidebar-nav .nav-agent-row', { state: 'attached' });
    if (viewport.touch) {
      await page.click('#sidebar-button');
      await page.waitForFunction(() => document.body.classList.contains('menu-open') && document.querySelector('#sidebar').getBoundingClientRect().x === 0);
    }

    // The heading has no collapse chevron, and the filter button sits centred on its line.
    assert.equal(await page.locator('#nav-group-agent-management .nav-group-toggle').count(), 0);
    const centres = await page.evaluate(() => {
      const title = document.querySelector('#nav-group-agent-management > .nav-group-title');
      const text = document.createRange();
      text.selectNodeContents(title.firstChild);
      return [text.getBoundingClientRect(), title.querySelector('.nav-agent-filter').getBoundingClientRect()]
        .map((box) => box.top + box.height / 2);
    });
    assert.ok(Math.abs(centres[0] - centres[1]) <= 2, `heading centre ${centres[0]}, filter centre ${centres[1]}`);

    // Normally only starred agents show, with no handle or star.
    assert.deepEqual(await names(page), ['Gamma', 'Beta']);
    assert.deepEqual(await row(page, 'gamma').evaluate((node) => [...node.children].map((child) => child.classList[child.classList.length - 1])),
      ['nav-item', 'nav-agent-chat']);

    // The filter button turns editing on: every agent, in saved order, with handle and star.
    // Beta, unknown to the saved order, joins the bottom starred. Toggling saves nothing.
    await page.locator('#sidebar-nav .nav-agent-filter').click();
    assert.equal(await page.locator('#sidebar-nav .nav-agent-filter').getAttribute('aria-pressed'), 'true');
    assert.deepEqual(await names(page), ['Gamma', 'Alpha', 'Beta']);
    assert.equal(puts.length, 0);
    // The filter sits in the rightmost icon column: over the stars while editing, the chat buttons otherwise.
    const column = () => page.evaluate(() => {
      const filter = document.querySelector('#nav-group-agent-management .nav-agent-filter').getBoundingClientRect();
      const last = document.querySelector('#nav-group-agent-management .nav-agent-row').lastElementChild;
      const icon = last.getBoundingClientRect();
      return [filter.left, filter.right, icon.left, icon.right];
    });
    const editingColumn = await column();
    assert.ok(Math.abs(editingColumn[0] - editingColumn[2]) <= 1 && Math.abs(editingColumn[1] - editingColumn[3]) <= 1, `editing: filter vs star ${editingColumn}`);
    assert.equal(await row(page, 'alpha').locator('.nav-agent-star').getAttribute('aria-pressed'), 'false');
    assert.equal(await row(page, 'beta').locator('.nav-agent-star').getAttribute('aria-pressed'), 'true');
    // Controls read left to right: handle, agent, new chat, star.
    assert.deepEqual(await row(page, 'alpha').evaluate((node) => [...node.children].map((child) => child.classList[child.classList.length - 1])),
      ['nav-agent-handle', 'nav-item', 'nav-agent-chat', 'nav-agent-star']);
    // The name keeps most of the row: the controls never squeeze it to a few letters.
    const nameWidth = await row(page, 'alpha').locator('.nav-label').evaluate((node) => node.getBoundingClientRect().width);
    const rowWidth = await row(page, 'alpha').evaluate((node) => node.getBoundingClientRect().width);
    assert.ok(nameWidth >= rowWidth * 0.45, `name ${nameWidth}px of a ${rowWidth}px row`);

    // The archived agent sits in its own group, without handle or star.
    assert.equal(await page.locator('#sidebar-nav .nav-group-name', { hasText: 'Archived (1)' }).count(), 1);
    assert.equal(await row(page, 'old').locator('.nav-agent-control').count(), 0);

    // Starring saves with the revision read, and a star click never navigates.
    const before = await page.evaluate(() => location.hash);
    await row(page, 'alpha').locator('.nav-agent-star').click();
    await page.waitForFunction(() => document.querySelector('.nav-agent-row[data-agent-id="alpha"] .nav-agent-star').getAttribute('aria-pressed') === 'true');
    await page.waitForFunction(() => window.fetch && true);
    await expectPuts(page, 1);
    assert.deepEqual(puts[0], { order: ['gamma', 'alpha', 'beta'], starred: ['gamma', 'alpha', 'beta'], archived: [], shelf_shown: [], shelf_hidden: ['alpha'], hide_unstarred: false, expected_revision: 4, csrf: 'fixture' });
    assert.equal(await page.evaluate(() => location.hash), before);

    // Unstar Beta; leaving editing hides it and the controls, without reordering anything.
    await row(page, 'beta').locator('.nav-agent-star').click();
    await expectPuts(page, 2);
    assert.equal(puts[1].expected_revision, 5);
    await page.locator('#sidebar-nav .nav-agent-filter').click();
    assert.deepEqual(await names(page), ['Gamma', 'Alpha']);
    assert.equal(await page.locator('#nav-group-agent-management .nav-agent-handle, #nav-group-agent-management .nav-agent-star').count(), 0);
    const normalColumn = await column();
    assert.ok(Math.abs(normalColumn[0] - normalColumn[2]) <= 1 && Math.abs(normalColumn[1] - normalColumn[3]) <= 1, `normal: filter vs chat ${normalColumn}`);
    await page.locator('#sidebar-nav .nav-agent-filter').click();
    assert.deepEqual(await names(page), ['Gamma', 'Alpha', 'Beta']);
    assert.equal(puts.length, 2);

    // The handle moves a row with the arrow keys and keeps focus.
    await row(page, 'beta').locator('.nav-agent-handle').focus();
    await page.keyboard.press('ArrowUp');
    await expectPuts(page, 3);
    assert.deepEqual(await names(page), ['Gamma', 'Beta', 'Alpha']);
    assert.equal(await page.evaluate(() => document.activeElement?.closest('.nav-agent-row')?.dataset.agentId), 'beta');
    assert.deepEqual(puts[2].order, ['gamma', 'beta', 'alpha']);

    // No agent's corner widget appears by itself, though every agent's widget is available here.
    await page.waitForTimeout(500);
    assert.equal(await page.locator('.wa-chat-launcher').count(), 0);

    // The chat button starts a new session with that agent.
    if (viewport.touch && !(await page.evaluate(() => document.body.classList.contains('menu-open')))) {
      await page.click('#sidebar-button');
    }
    // With a mouse the button shows only while its row is hovered, as a person would point at it.
    if (!viewport.touch) await row(page, 'gamma').hover();
    await row(page, 'gamma').locator('.nav-agent-chat').click();
    await page.waitForFunction(() => true);
    await expectSessions(page, 1);
    assert.equal(sessions[0].agent_id, 'gamma');

    // Each agent's chat opens in its own widget; a second agent adds a second launcher.
    await page.waitForSelector('.wa-chat-launcher[data-agent="gamma"]', { state: 'attached' });
    // On a phone the sidebar slides away so the widget opens as the full chat.
    if (viewport.touch) assert.equal(await page.evaluate(() => document.body.classList.contains('menu-open')), false);
    // The first widget's open window may cover part of the sidebar, so press the button directly.
    await row(page, 'alpha').locator('.nav-agent-chat').evaluate((button) => button.click());
    await expectSessions(page, 2);
    await page.waitForSelector('.wa-chat-launcher[data-agent="alpha"]', { state: 'attached' });
    assert.equal(await page.locator('.wa-chat-launcher[data-agent="gamma"]').count(), 1);
    // The × in a sidebar widget's top-right corner removes that widget only.
    await page.locator('.wa-chat-launcher[data-agent="gamma"] .wa-launcher-corner.tr').evaluate((button) => button.click());
    await page.waitForSelector('.wa-chat-launcher[data-agent="gamma"]', { state: 'detached' });
    assert.equal(await page.locator('.wa-chat-launcher[data-agent="alpha"]').count(), 1);
    // On the app's own pages the corner chat runs no page rules and shows no saved suggestion,
    // whatever the descriptor holds.
    await page.evaluate(() => document.querySelector('#page-body').click());
    await page.waitForTimeout(300);
    assert.deepEqual(await page.evaluate(() => Object.keys(localStorage).filter((key) => key.startsWith('webagent.widget.triggers.fired:'))), []);
    assert.equal(await page.locator('.wa-suggest-bubble').count(), 0);

    assert.deepEqual(errors, []);
    await context.close();
  });
}

test('the agent menu renames, confirms deletes by name and leaves into the personal archive', async () => {
  saved = { order: ['alpha', 'beta', 'gamma'], starred: ['alpha', 'beta', 'gamma'], archived: [], hide_unstarred: false, revision: 1, configured: true };
  puts = [];
  writes = [];
  const page = await browser.newPage({ viewport: { width: 1280, height: 900 } });
  page.setDefaultTimeout(8000);
  const errors = [];
  page.on('pageerror', (error) => errors.push(error.message));
  await page.goto(`http://127.0.0.1:${server.address().port}/web/index.html#/sessions`);
  await page.waitForSelector('#sidebar-nav .nav-agent-row');
  const items = () => page.$$eval('.popover:not([inert]) .nav-agent-menu [role="menuitem"]', (nodes) => nodes.map((node) => node.dataset.action));

  // An owner's menu; a right-click never navigates.
  const before = await page.evaluate(() => location.hash);
  await row(page, 'alpha').click({ button: 'right' });
  assert.deepEqual(await items(), ['open', 'notifications', 'rename', 'archive', 'delete']);
  assert.equal(await page.evaluate(() => location.hash), before);

  // Permanent delete waits for the exact agent name.
  await page.locator('.popover:not([inert]) .nav-agent-menu [data-action="delete"]').click();
  const confirm = page.locator('.nav-agent-menu .popover-item.is-danger');
  assert.equal(await confirm.isDisabled(), true);
  await page.locator('.nav-agent-menu-input').fill('alpha');
  assert.equal(await confirm.isDisabled(), true);
  await page.locator('.nav-agent-menu-input').fill('Alpha');
  assert.equal(await confirm.isDisabled(), false);
  await page.keyboard.press('Escape');
  assert.equal(await page.locator('.popover:not([inert]) .nav-agent-menu').count(), 0);

  // Rename edits the name in the row and saves it with the agent's current revision.
  await row(page, 'alpha').click({ button: 'right' });
  await page.locator('.popover:not([inert]) .nav-agent-menu [data-action="rename"]').click();
  await page.locator('.nav-agent-rename').fill('Alpha Two');
  await page.keyboard.press('Enter');
  // It ends the agent's links, so it asks first.
  await page.locator('.confirm-dialog').getByText(/every link with “alpha-bcdfgh” stops working/).waitFor();
  await page.locator('.confirm-dialog').getByRole('button', { name: 'Rename' }).click();
  await page.waitForFunction(() => document.querySelector('.nav-agent-row[data-agent-id="alpha"] .nav-label')?.textContent === 'Alpha Two');
  assert.deepEqual(writes[0].body, { revision: 3, name: 'Alpha Two' });

  // Leaving into the archive archives the caller's sessions with that agent (not Main Chat)
  // and saves the agent in the personal archived list.
  await row(page, 'beta').click({ button: 'right' });
  assert.deepEqual(await items(), ['open', 'notifications', 'leave-archive', 'leave']);
  await page.locator('.popover:not([inert]) .nav-agent-menu [data-action="leave-archive"]').click();
  await page.waitForFunction(() => document.querySelector('.nav-agent-row.is-archived[data-agent-id="beta"]'));
  // Main Chat was kept, and the menu says so.
  await page.waitForFunction(() => /Main Chat/.test(document.querySelector('.nav-agent-menu-status')?.textContent || ''));
  assert.deepEqual(writes.slice(1).map((write) => write.path), ['/api/v3/sessions/s1/archive']);
  assert.equal(writes[1].body.expected_revision, 2);
  assert.deepEqual(puts.at(-1).archived, ['beta']);
  assert.deepEqual(await names(page), ['Alpha Two', 'Gamma']);
  ACTIVE[0].name = 'Alpha';
  assert.deepEqual(errors, []);
  await page.close();
});

test('a long press opens the agent menu on a phone', async () => {
  saved = { order: ['alpha', 'beta', 'gamma'], starred: ['alpha', 'beta', 'gamma'], archived: [], hide_unstarred: false, revision: 1, configured: true };
  const context = await browser.newContext({ viewport: { width: 390, height: 844 }, hasTouch: true, isMobile: true });
  const page = await context.newPage();
  page.setDefaultTimeout(8000);
  await page.goto(`http://127.0.0.1:${server.address().port}/web/index.html#/sessions`);
  await page.waitForSelector('#sidebar-nav .nav-agent-row', { state: 'attached' });
  await page.click('#sidebar-button');
  await page.waitForFunction(() => document.querySelector('#sidebar').getBoundingClientRect().x === 0);
  const box = await row(page, 'gamma').locator('.nav-label').boundingBox();
  const point = { pointerType: 'touch', clientX: box.x + 5, clientY: box.y + 5, bubbles: true };
  await row(page, 'gamma').locator('.nav-label').dispatchEvent('pointerdown', point);
  await page.waitForSelector('.popover:not([inert]) .nav-agent-menu');
  assert.deepEqual(await page.$$eval('.popover:not([inert]) .nav-agent-menu [role="menuitem"]', (nodes) => nodes.map((node) => node.dataset.action)), ['open', 'notifications', 'leave-archive', 'leave']);
  // The long press must not select the row's text.
  assert.equal(await row(page, 'gamma').evaluate((node) => getComputedStyle(node).userSelect), 'none');
  assert.equal(await page.locator('.popover:not([inert]) .nav-agent-menu [role="menuitem"]').first().evaluate((node) => getComputedStyle(node).userSelect), 'none');
  const menu = await page.locator('.popover:not([inert]) .nav-agent-menu').boundingBox();
  assert.ok(menu.x >= 0 && menu.x + menu.width <= 390, `menu inside the screen: ${menu.x}+${menu.width}`);

  // A simulated keyboard shrinks the visible area to 300px; the delete name box must stay above it.
  await page.keyboard.press('Escape');
  const kbRow = row(page, 'alpha').locator('.nav-label');
  const kbAt = await kbRow.boundingBox();
  await kbRow.dispatchEvent('pointerdown', { pointerType: 'touch', clientX: kbAt.x + 5, clientY: kbAt.y + 5, bubbles: true });
  await page.waitForSelector('.popover:not([inert]) .nav-agent-menu [data-action="delete"]');
  await page.locator('.popover:not([inert]) .nav-agent-menu [data-action="delete"]').click();
  await page.waitForSelector('.nav-agent-menu-input');
  await page.evaluate(() => {
    Object.defineProperty(window.visualViewport, 'height', { configurable: true, get: () => 300 });
    window.visualViewport.dispatchEvent(new Event('resize'));
  });
  const kbBox = await page.locator('.nav-agent-menu-input').boundingBox();
  assert.ok(kbBox.y >= 0 && kbBox.y + kbBox.height <= 300, `delete name box above the keyboard: ${kbBox.y}+${kbBox.height}`);
  await page.evaluate(() => { delete window.visualViewport.height; window.visualViewport.dispatchEvent(new Event('resize')); });
  await page.keyboard.press('Escape');

  // Renaming lifts the row to the top of the sidebar's scroller, so the keyboard cannot cover it.
  await page.keyboard.press('Escape');
  const alpha = row(page, 'alpha').locator('.nav-label');
  const at = await alpha.boundingBox();
  await alpha.dispatchEvent('pointerdown', { pointerType: 'touch', clientX: at.x + 5, clientY: at.y + 5, bubbles: true });
  await page.waitForSelector('.popover:not([inert]) .nav-agent-menu [data-action="rename"]');
  await page.locator('.popover:not([inert]) .nav-agent-menu [data-action="rename"]').click();
  await page.waitForSelector('.nav-agent-rename');
  const gap = await page.evaluate(() => {
    const field = document.querySelector('.nav-agent-rename').closest('.nav-agent-row');
    let scroller = field.parentElement;
    while (scroller && !/(auto|scroll)/.test(getComputedStyle(scroller).overflowY)) scroller = scroller.parentElement;
    return field.getBoundingClientRect().top - scroller.getBoundingClientRect().top;
  });
  assert.ok(gap >= 0 && gap <= 24, `renamed row near the top of the sidebar: ${gap}`);
  await context.close();
});

test('a stale save reloads the saved sidebar', async () => {
  saved = { order: ['alpha', 'beta', 'gamma'], starred: ['alpha', 'beta', 'gamma'], hide_unstarred: false, revision: 1, configured: true };
  puts = [];
  sessions = [];
  const page = await browser.newPage({ viewport: { width: 1280, height: 900 } });
  page.setDefaultTimeout(8000);
  await page.goto(`http://127.0.0.1:${server.address().port}/web/index.html#/sessions`);
  await page.waitForSelector('#sidebar-nav .nav-agent-row');
  await page.locator('#sidebar-nav .nav-agent-filter').click();
  // Another tab saves first.
  saved = { order: ['gamma', 'beta', 'alpha'], starred: ['gamma'], hide_unstarred: false, revision: 2, configured: true };
  await row(page, 'alpha').locator('.nav-agent-star').click();
  await expectPuts(page, 1);
  await page.waitForFunction(() => [...document.querySelectorAll('#nav-group-agent-management .nav-agent-row .nav-label')].map((node) => node.textContent).join() === 'Gamma,Beta,Alpha');
  assert.equal(await row(page, 'beta').locator('.nav-agent-star').getAttribute('aria-pressed'), 'false');
  await page.close();
});

async function expectPuts(page, count) {
  for (let tries = 0; tries < 80 && puts.length < count; tries += 1) await page.waitForTimeout(50);
  assert.equal(puts.length, count, `expected ${count} sidebar saves`);
}

async function expectSessions(page, count) {
  for (let tries = 0; tries < 80 && sessions.length < count; tries += 1) await page.waitForTimeout(50);
  assert.equal(sessions.length, count, `expected ${count} new sessions`);
}
