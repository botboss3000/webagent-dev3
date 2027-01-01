// Permissions & Actions page (settings look), phone and desktop: the connect card shows the
// assistant's addresses, a lapsed saved approval opens by itself, changing its match enables
// "Save change" which sends match and reach together, and tool use is one figure row per tool.
import http from 'node:http';
import fs from 'node:fs/promises';
import path from 'node:path';
import assert from 'node:assert/strict';
const {chromium} = await import(process.env.PLAYWRIGHT_MODULE || 'playwright');
const root = path.resolve(new URL('../../../..', import.meta.url).pathname);
const server = http.createServer(async (req, res) => {
  try {
    const url = new URL(req.url, 'http://localhost');
    if (url.pathname === '/') {
      res.setHeader('content-type', 'text/html');
      res.end('<!doctype html><meta name="viewport" content="width=device-width,initial-scale=1">' + ['/web/shell/tokens.css', '/web/components/config-rows/config-rows.css',
        '/web/pages/shared/settings-look/settings-look.css', '/web/pages/shared/settings-look/records.css'].map((href) => '<link rel="stylesheet" href="' + href + '">').join('') + '<body></body>');
      return;
    }
    if (url.pathname.startsWith('/config/')) { res.setHeader('content-type', 'application/json'); res.end('{"enabled":false}'); return; }
    const file = path.resolve(root, '.' + url.pathname);
    if (!file.startsWith(root + '/web/')) throw Error('outside');
    res.setHeader('content-type', file.endsWith('.css') ? 'text/css' : file.endsWith('.json') ? 'application/json' : 'text/javascript');
    res.end(await fs.readFile(file));
  } catch { res.statusCode = 404; res.end('missing'); }
});
await new Promise((resolve) => server.listen(0, '127.0.0.1', resolve));
let browser;
try {
  browser = await chromium.launch({headless: true, executablePath: process.env.CHROMIUM_PATH, args: ['--no-sandbox']});
  for (const width of [390, 1280]) {
    const page = await (await browser.newContext({viewport: {width, height: 900}})).newPage();
    page.setDefaultTimeout(6000);
    const errors = [];
    page.on('pageerror', (error) => errors.push(error.message));
    await page.goto('http://127.0.0.1:' + server.address().port + '/');
    const result = await page.evaluate(async () => {
      const {renderPermissionsActions} = await import('/web/pages/agent/permissions-actions/page.js');
      const host = document.createElement('main');
      document.body.append(host);
      window.sent = [];
      const request = async (url, method = 'GET', body) => {
        if (method !== 'GET') { sent.push({url, body}); return {}; }
        if (url.endsWith('/access-summary')) return {outside_access: {addresses: {mcp: 'https://example.test/mcp'}}};
        if (url.endsWith('/saved-approvals')) return {enabled: true, agent_wide: true, revision: 4,
          entries: [{id: 'e1', tool: 'web_fetch', match: 'values', reach: 'chat', session_id: 's1', fixed: {url: 'x'}, created_ms: 1000, lapsed: true}]};
        if (url.endsWith('/tool-use')) return {tools: [{tool: 'web_fetch', calls: 3, asked: 1, saved: 2, repeats: {held: 1}}]};
        if (url.startsWith('/actions')) return {actions: []};
        return {};
      };
      await renderPermissionsActions(host, request, {agentId: 'a1'});
      const connect = () => [...host.querySelectorAll('.card-title')].some((title) => title.textContent === 'Connect your assistant');
      for (let tries = 0; tries < 50 && !(connect() && host.querySelector('.record-card .mode-row') && host.querySelector('.figure-value')); tries++) await new Promise((resolve) => setTimeout(resolve, 100));
      const cards = [...host.querySelectorAll('.card-title')].map((title) => title.textContent);
      const approval = host.querySelector('.record-card .mode-row');
      const save = [...approval.querySelectorAll('button')].find((button) => button.textContent === 'Save change');
      const before = save.disabled;
      const match = approval.querySelector('select');
      match.value = 'any';
      match.dispatchEvent(new Event('change', {bubbles: true}));
      await new Promise((resolve) => setTimeout(resolve, 50));
      const after = save.disabled;
      save.click();
      await new Promise((resolve) => setTimeout(resolve, 100));
      return {cards, open: approval.classList.contains('expanded'), before, after, sent,
        figure: host.querySelector('.figure-row .figure-value')?.textContent, wide: document.documentElement.scrollWidth <= innerWidth};
    });
    assert.deepEqual(result.cards.filter((title) => title !== 'Permissions & Actions'), ['Connect your assistant', 'Saved Approvals', 'Actions', 'Tool Use']);
    assert.equal(result.open, true, 'a lapsed approval opens');
    assert.deepEqual([result.before, result.after], [true, false]);
    assert.deepEqual(result.sent, [{url: '/agents/a1/saved-approvals/e1', body: {expected_revision: 4, action: 'change', match: 'any', reach: 'chat'}}]);
    assert.equal(result.figure, '3 calls');
    assert.equal(result.wide, true, 'no sideways scroll at ' + width);
    assert.deepEqual(errors, []);
  }
  console.log('permissions and actions: connect card, saved approval change, tool use, phone and desktop pass');
} finally {
  await browser?.close();
  server.close();
}
