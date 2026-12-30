// An agent stopped by the safety check, in the real shell: the owner and an administrator see it
// in the sidebar and read the reason on its page, only the administrator can check it again, and
// everyone else reads that it is unavailable.

import test from 'node:test';
import assert from 'node:assert/strict';
import { createServer } from 'node:http';
import { readFile } from 'node:fs/promises';
import { fileURLToPath } from 'node:url';
import path from 'node:path';

const ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '../../../..');
const { chromium } = await import(process.env.PLAYWRIGHT_MODULE || 'playwright');
const TYPES = { '.html': 'text/html', '.css': 'text/css', '.js': 'text/javascript', '.json': 'application/json', '.svg': 'image/svg+xml' };
const ID = 'agent_closed';
const OPEN = { id: 'alpha', name: 'Alpha', status: 'active', is_owner: true, can_manage: true, revision: 1 };

let viewer;
let back;
let checks;
const server = createServer(async (request, response) => {
  const url = new URL(request.url, 'http://127.0.0.1');
  const json = (status, body) => { response.writeHead(status, { 'content-type': 'application/json', 'cache-control': 'no-store' }); response.end(JSON.stringify(body)); };
  if (url.pathname === '/api/v3/auth/setup-status') return json(200, { initialized: true });
  if (url.pathname === '/api/v3/auth/me') return json(200, { is_admin: viewer === 'admin', user_id: viewer, csrf_token: 'fixture' });
  if (url.pathname === '/api/v3/models/agents') {
    const knows = viewer !== 'member' && !back;
    return json(200, {
      agents: back ? [OPEN, { ...OPEN, id: ID, name: 'Closed' }] : [OPEN],
      stopped: knows ? [{ id: ID, is_owner: viewer === 'owner', reason: 'Agent database contains foreign rows', stopped_at: 1798100000, folder_created_at: 1790000000, can_check: viewer === 'admin' }] : [],
    });
  }
  if (url.pathname === '/api/v3/user/agent-sidebar') return json(200, { order: [], starred: ['alpha'], archived: [], hide_unstarred: false, revision: 1 });
  if (url.pathname === `/api/v3/admin/access/agents/${ID}/safety-check` && request.method === 'POST') {
    checks += 1;
    if (checks === 1) return json(200, { open: false, reason: 'Agent database is missing' });
    back = true;
    return json(200, { open: true });
  }
  if (url.pathname.startsWith('/api/') || url.pathname.startsWith('/config/')) return json(404, { error: 'not found' });
  try {
    const file = path.resolve(ROOT, '.' + url.pathname);
    if (!file.startsWith(path.join(ROOT, 'web') + path.sep)) throw Error('outside');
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

for (const size of [{ name: 'desktop', width: 1280, height: 900 }, { name: 'phone', width: 390, height: 844 }]) {
  for (const who of ['owner', 'admin', 'member']) {
    test(`a stopped agent for ${who} (${size.name})`, async () => {
      viewer = who;
      back = false;
      checks = 0;
      const context = await browser.newContext({ viewport: { width: size.width, height: size.height } });
      const page = await context.newPage();
      page.setDefaultTimeout(8000);
      const errors = [];
      page.on('pageerror', (error) => errors.push(error.message));
      await page.goto(`http://127.0.0.1:${server.address().port}/web/index.html#/agents/${ID}`);
      await page.waitForSelector('#sidebar-nav .nav-agent-row', { state: 'attached' });
      const row = page.locator(`#sidebar-nav .nav-agent-row[data-agent-id="${ID}"]`);
      const card = page.locator('.agent-stopped');
      if (who === 'member') {
        await page.getByText('This agent is unavailable.').waitFor();
        assert.equal(await card.count(), 0);
        assert.equal(await row.count(), 0);
      } else {
        await card.waitFor();
        assert.match(await card.innerText(), /Stopped by the safety check[\s\S]*foreign rows[\s\S]*agent_closed[\s\S]*Folder created/i);
        assert.equal(await row.locator('.nav-label').textContent(), `${ID} (stopped)`);
        assert.equal(await row.locator('button.nav-agent-chat').count(), 0);
        const fits = await card.evaluate((node) => node.getBoundingClientRect().right <= innerWidth && node.scrollWidth <= node.clientWidth);
        assert.ok(fits, 'the card is wider than the page');
        const button = card.getByRole('button', { name: 'Check again' });
        if (process.env.SHOTS) await page.waitForTimeout(3000);
        if (process.env.SHOTS) await page.screenshot({ path: path.join(process.env.SHOTS, `${who}-${size.name}.png`) });
        if (who === 'owner') {
          assert.equal(await button.count(), 0);
        } else {
          await button.click();
          await card.getByText('Still stopped: Agent database is missing').waitFor();
          await button.click();
          await page.waitForSelector('.agent-page-tabs', { state: 'attached' });
          await page.waitForFunction(() => document.querySelector('.agent-page-tabs')?.parentElement?.classList.contains('carousel-host'));
          const tabs = await page.evaluate(() => {
            const strip = document.querySelector('.agent-page-tabs'), host = strip.parentElement;
            return { carousel: strip.classList.contains('carousel'), host: host.classList.contains('carousel-host'),
              buttons: host.querySelectorAll('.carousel-chevron').length };
          });
          assert.deepEqual(tabs, { carousel: true, host: true, buttons: 2 });
          assert.equal(await card.count(), 0);
          assert.equal(checks, 2);
        }
      }
      assert.deepEqual(errors, []);
      await context.close();
    });
  }
}
