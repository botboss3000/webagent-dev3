// The Abilities page's own-browser rows (own-levels.js) at phone and desktop width: five rows that
// fit the width, hidden under the server browser, shown once the setting is saved as Own without a
// reload, and a change saves own_<tool> on the selected level.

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
      res.end('<!doctype html><meta name="viewport" content="width=device-width,initial-scale=1"><link rel="stylesheet" href="/web/shell/tokens.css"><link rel="stylesheet" href="/web/shell/shell.css"><link rel="stylesheet" href="/web/pages/shared/abilities/ability-table.css"><body style="margin:0"><div id="host" class="v3-ability-tools"></div></body>');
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
      const { buildOwnLevels } = await import('/web/pages/agent/abilities/own-levels.js');
      window.saved = [];
      window.data = { settings: { browser_control: { browser: 'server' } },
        capability_levels: { revision: 4, levels: { member: { tool_permissions: { browser_read: 'allow' } } } } };
      const request = async (url, method, body) => {
        window.saved.push([url, method, body]);
        return { capability_levels: { revision: 5, levels: { member: body.level } } };
      };
      const status = document.createElement('p');
      document.querySelector('#host').append(buildOwnLevels({ data: window.data, levelId: 'member', canEdit: true, request, scope: '/agents/a1', status }), status);
    });
    const block = page.locator('#host > .list-row');
    assert.equal(await block.isVisible(), false, name + ': hidden under the server browser');
    await page.evaluate(() => {
      window.data.settings = { browser_control: { browser: 'own' } };
      document.dispatchEvent(new CustomEvent('ability-settings-saved', { detail: { ability: 'browser_control' } }));
    });
    assert.equal(await block.isVisible(), true, name + ': shown once the setting is Own, without a reload');
    await block.click();
    await page.locator('select[data-own-tool]').first().waitFor();
    assert.equal(await page.locator('select[data-own-tool]').count(), 5);
    const fit = await page.evaluate(() => [...document.querySelectorAll('select[data-own-tool]')]
      .every((s) => s.getBoundingClientRect().right <= innerWidth) && document.documentElement.scrollWidth <= innerWidth);
    assert.equal(fit, true, name + ': the rows fit the width');
    assert.deepEqual(await page.locator('select[data-own-tool="browser_sign_in"] option').evaluateAll((o) => o.map((x) => x.value)), ['', 'off']);
    await page.selectOption('select[data-own-tool="browser_input"]', 'off');
    await page.waitForTimeout(200);
    const [[url, method, body]] = await page.evaluate(() => window.saved);
    assert.equal(url, '/agents/a1/capability-levels/member');
    assert.equal(method, 'PUT');
    assert.deepEqual(body.level.tool_permissions, { browser_read: 'allow', own_browser_input: 'off' });
    await page.screenshot({ path: process.env.SHOTS ? `${process.env.SHOTS}/own-levels-${name}.png` : undefined, fullPage: true });
    await page.close();
  }
  console.log('own-browser rows: ok');
} finally {
  await browser?.close();
  server.close();
}
