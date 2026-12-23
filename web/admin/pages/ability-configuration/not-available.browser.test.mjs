// Browser fixture for the administrator Ability configuration page: a connected service with no
// working code reads "Not available yet" in its group's list, while a working entry, and a System
// entry the engine runs itself, keep their plain description. Only the API answers are fixtures.

import test from 'node:test';
import assert from 'node:assert/strict';
import { createServer } from 'node:http';
import { readFile } from 'node:fs/promises';
import { fileURLToPath } from 'node:url';
import path from 'node:path';

const HERE = path.dirname(fileURLToPath(import.meta.url));
const WEB = path.resolve(HERE, '../../..');
const TYPES = { '.html': 'text/html; charset=utf-8', '.css': 'text/css; charset=utf-8', '.js': 'text/javascript; charset=utf-8' };
const FIXTURE = `<!DOCTYPE html><html lang="en"><head><meta charset="utf-8"><title>Ability configuration fixture</title>
<link rel="stylesheet" href="/web/shell/tokens.css"></head><body><div id="mount"></div></body></html>`;

const ABILITIES = {
  abilities: [
    { id: 'shopify', name: 'Shopify', description: 'Store, product and order management.', group: 'Commerce',
      group_name: 'Commerce', readiness: 'pending', installed: false, visibility: 'off',
      tools: [{ name: 'shopify_list_products', supported: false }] },
    { id: 'stripe_live', name: 'Working shop', description: 'A shop that works.', group: 'Commerce',
      group_name: 'Commerce', readiness: 'ready', installed: true, visibility: 'loaded',
      tools: [{ name: 'shop_list', supported: true }] },
    { id: 'boot_orphan_resume', name: 'Resume Runs at Startup', description: 'Resume interrupted runs.',
      group: 'System', group_name: 'System', kind: 'service', readiness: 'pending', installed: false,
      visibility: 'loaded', tools: [] },
  ],
};

function startServer() {
  const server = createServer(async (request, response) => {
    const url = new URL(request.url, 'http://127.0.0.1');
    const send = (status, body, type = 'application/json; charset=utf-8') => {
      response.writeHead(status, { 'content-type': type, 'cache-control': 'no-store' });
      response.end(body);
    };
    if (url.pathname === '/api/v3/auth/me') return send(200, JSON.stringify({ is_admin: true, user_id: 'fixture', csrf_token: 'fixture' }));
    if (url.pathname === '/api/v3/agents/shared_default/abilities') return send(200, JSON.stringify(ABILITIES));
    if (url.pathname === '/api/v3/admin/app-defaults/drafts') return send(200, JSON.stringify({ revision: 1, drafts: [] }));
    if (url.pathname === '/fixture.html') return send(200, FIXTURE, TYPES['.html']);
    if (!url.pathname.startsWith('/web/')) return send(404, '{"error":"not found"}');
    try {
      const file = path.join(WEB, url.pathname.slice('/web/'.length));
      return send(200, await readFile(file), TYPES[path.extname(file)] || 'application/octet-stream');
    } catch {
      return send(404, '{"error":"not found"}');
    }
  });
  return new Promise((resolve) => {
    server.listen(0, '127.0.0.1', () => resolve({ server, origin: `http://127.0.0.1:${server.address().port}` }));
  });
}

test('a connected service with no working code reads Not available yet on the Ability configuration page', async () => {
  const { chromium } = await import(process.env.PLAYWRIGHT_MODULE || 'playwright');
  const { server, origin } = await startServer();
  const browser = await chromium.launch({ headless: true, executablePath: process.env.CHROMIUM_PATH, args: ['--no-sandbox'] });
  try {
    for (const width of [390, 1280]) {
      const context = await browser.newContext({ viewport: { width, height: 900 }, hasTouch: width === 390, isMobile: width === 390 });
      const page = await context.newPage();
      const errors = [];
      page.on('pageerror', (error) => errors.push(String(error)));
      page.setDefaultTimeout(8000);
      await page.goto(`${origin}/fixture.html`, { waitUntil: 'load' });
      await page.evaluate(async () => {
        const { start } = await import('/web/admin/pages/ability-configuration/page.js');
        await start(document.getElementById('mount'));
      });
      const hint = (id) => page.$eval(`.spl-row[data-register-link="${id}"] .spl-hint`, (node) => node.textContent);
      assert.equal(await hint('shopify'), 'Not available yet: Store, product and order management.', `at ${width}px`);
      assert.equal(await hint('stripe_live'), 'A shop that works.');
      assert.equal(await hint('boot_orphan_resume'), 'Resume interrupted runs.', 'a System entry the engine runs is not marked');
      assert.deepEqual(errors, []);
      await context.close();
    }
  } finally {
    await browser.close();
    await new Promise((resolve) => server.close(resolve));
  }
});
