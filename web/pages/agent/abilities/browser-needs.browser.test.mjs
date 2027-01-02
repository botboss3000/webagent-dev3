// The Abilities page's row about visitors and helper addresses (browser-needs.js) at phone and desktop width: what it
// says without a site, a site checked and its addresses added only when the owner presses Add, a shared host left
// out until chosen, and a site that was just added and saved checked by itself.

import http from 'node:http';
import fs from 'node:fs/promises';
import path from 'node:path';
import assert from 'node:assert/strict';
const { chromium } = await import(process.env.PLAYWRIGHT_MODULE || 'playwright');
const root = path.resolve(new URL('../../../..', import.meta.url).pathname);
const TYPES = { '.css': 'text/css; charset=utf-8', '.js': 'text/javascript; charset=utf-8' };
const server = http.createServer(async (req, res) => {
  try {
    const url = new URL(req.url, 'http://localhost');
    if (url.pathname === '/') {
      res.setHeader('content-type', 'text/html');
      res.end('<!doctype html><meta name="viewport" content="width=device-width,initial-scale=1"><link rel="stylesheet" href="/web/shell/tokens.css"><link rel="stylesheet" href="/web/shell/shell.css"><link rel="stylesheet" href="/web/components/list/list.css"><link rel="stylesheet" href="/web/components/config-rows/config-rows.css"><link rel="stylesheet" href="/web/components/button/button.css"><link rel="stylesheet" href="/web/pages/shared/abilities/ability-table.css"><body style="margin:0"><div id="host" class="v3-ability-tools"></div></body>');
      return;
    }
    const file = path.resolve(root, '.' + url.pathname);
    if (!file.startsWith(root + '/web/')) throw Error('outside');
    res.setHeader('content-type', TYPES[path.extname(file)] || 'application/octet-stream');
    res.end(await fs.readFile(file));
  } catch {
    res.statusCode = 404;
    res.end('missing');
  }
});
await new Promise((resolve) => server.listen(0, '127.0.0.1', resolve));
let browser;
try {
  browser = await chromium.launch({ headless: true, executablePath: process.env.CHROMIUM_PATH, args: ['--no-sandbox'] });
  for (const [name, viewport] of [['phone', { width: 390, height: 844 }], ['desktop', { width: 1280, height: 800 }]]) {
    const page = await browser.newPage({ viewport });
    page.setDefaultTimeout(6000);
    await page.goto('http://127.0.0.1:' + server.address().port + '/');
    await page.evaluate(async () => {
      const { buildBrowserNeeds } = await import('/web/pages/agent/abilities/browser-needs.js');
      const { buildAdministratorControls } = await import('/web/pages/agent/abilities/administrator.js');
      const hidden_when = { browser: ['server', 'own', 'both'] };
      const ability = { id: 'browser_control', config: { settings: [
        { key: 'browser', label: 'Browser', type: 'select', default: 'server', options: [{ value: 'server', label: 'Server' }, { value: 'page', label: 'Page' }] },
        { key: 'unrestricted', label: 'Unrestricted', type: 'boolean', default: false },
        { key: 'allow_sites', label: 'Allowed sites', type: 'text', default: '', hidden_when: { unrestricted: true, ...hidden_when } },
        { key: 'helper_sites', label: 'Helper addresses', type: 'text', default: '', max_length: 4000, hidden_when },
      ] } };
      window.found = { 'shop.example': ['www.shop.example', 'cdn.example', 'cdn.jsdelivr.net', 'ads.example'], 'new.example': ['new.example'] };
      window.checked = [];
      window.fetch = async (path) => Response.json(path.endsWith('/auth/me') ? { csrf_token: 'x' } : { unrestricted: false, sites: window.rules, blocked: [] });
      window.draw = (settings, agentId = 'a1') => {
        const data = { authority: { can_manage: true }, agent_id: 'a1', revision: 1, settings: { browser_control: settings } };
        window.data = data;
        window.rules = (settings.allow_sites || '').split(',').filter(Boolean);
        const status = document.createElement('p');
        const panel = buildAdministratorControls({ ability, data, scope: '/agents/a1', levelId: 'operator', status,
          request: async (_path, _method, body) => ({ revision: 2, settings: { browser_control: body.settings } }) });
        const rows = [...panel.children];
        const find = async ({ site }) => { window.checked.push(site); return window.found[site]; };
        document.querySelector('#host').replaceChildren(...rows, buildBrowserNeeds({ data, agentId, canEdit: true, find,
          helpersRow: () => rows.find((row) => row.dataset.draftKey === 'setting/browser_control/helper_sites') }), status);
        document.querySelector('#host').className = 'v3-ability-tools ab-rows';
      };
      window.draw({ browser: 'server', allow_sites: 'shop.example' });
    });
    const block = page.locator('.ab-expandable', { hasText: 'Visitors and helper addresses' });
    const row = (label) => page.locator('#host > .cfr-row', { hasText: label });
    assert.equal(await block.isVisible(), false, name + ': nothing under another browser');
    assert.equal(await row('Helper addresses').isVisible(), false);
    await page.evaluate(() => window.draw({ browser: 'page', unrestricted: true }, 'other'));
    assert.match(await block.textContent(), /Visitors have no browser: no sites are listed/);
    assert.equal(await row('Allowed sites').isVisible(), true, name + ': the visitors’ list shows beside Unrestricted');
    await page.evaluate(() => window.draw({ browser: 'page', allow_sites: 'shop.example', block_sites: 'ads.example' }));
    assert.match(await block.textContent(), /Visitors reach 1 site and 0 helper addresses/);
    await block.click();
    await page.getByRole('button', { name: 'Check what shop.example needs' }).click();
    const boxes = page.locator('.browser-needs-host');
    await boxes.first().waitFor();
    assert.deepEqual(await boxes.locator('input').evaluateAll((all) => all.map((box) => [box.value, box.checked])), [['cdn.example', true], ['cdn.jsdelivr.net', false]]);
    assert.match(await boxes.nth(1).textContent(), /Anybody can put files at this address/);
    assert.equal(await page.evaluate(() => window.data.settings.browser_control.helper_sites), undefined, name + ': nothing is added by itself');
    await page.waitForTimeout(100);
    if (process.env.SHOTS) await page.screenshot({ path: `${process.env.SHOTS}/browser-needs-${name}.png`, fullPage: true });
    assert.equal(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth), true, name + ': it fits the width');
    await page.getByRole('button', { name: 'Add 1' }).click();
    await page.getByText('Press Save to keep it').waitFor();
    assert.equal(await page.evaluate(() => window.data.settings.browser_control.helper_sites), 'cdn.example');
    assert.match(await row('Helper addresses').locator('textarea').inputValue(), /cdn\.example/);
    assert.match(await block.textContent(), /1 helper address,/);
    // Saved with a new site: the page is drawn again, and only that one is checked.
    await page.evaluate(() => { window.checked = []; window.draw({ browser: 'page', allow_sites: 'shop.example,new.example' }); });
    await page.waitForFunction(() => window.checked.length > 0);
    await page.getByText('Asks for nothing else').waitFor();
    assert.deepEqual(await page.evaluate(() => window.checked), ['new.example']);
    await page.close();
  }
  console.log('visitors row: ok');
} finally {
  await browser?.close();
  server.close();
}
