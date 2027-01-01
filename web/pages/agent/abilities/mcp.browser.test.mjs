// The MCP connection form: its managers edit it from a level view, everyone else only reads it.
// The real page module runs; only the backend responses are fixtures.
import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs/promises';
import http from 'node:http';

const root = new URL('../../../../', import.meta.url);
const html = `<!doctype html><html><body><div id="host"></div><script type="module" src="/fixture.js"></script></body></html>`;
const fixture = `
import {buildMcpControls} from '/web/pages/agent/abilities/mcp.js';
const connection = (id, can_edit) => ({id, name: id, endpoint: 'https://' + id + '.example.com/mcp', enabled: true,
  revision: 1, allowed_tools: ['read'], tools: [], authenticated: false, can_edit});
window.sent = [];
const request = async (path, method = 'GET', body) => { if (method !== 'GET') window.sent.push({path, method, body}); return {revision: 1, available: true,
  connections: [connection('mine', true), connection('owners', false)]}; };
const canManage = new URLSearchParams(location.search).get('manage') === '1';
document.getElementById('host').append(buildMcpControls({ability: {id: 'mcp'}, request,
  scope: '/api/v3/agents/a', canManage, levelId: 'operator'}));
`;

function serve() {
  const server = http.createServer(async (req, res) => {
    const path = new URL(req.url, 'http://x').pathname;
    if (path === '/') { res.setHeader('content-type', 'text/html'); res.end(html); return; }
    if (path === '/fixture.js') { res.setHeader('content-type', 'text/javascript'); res.end(fixture); return; }
    if (!path.startsWith('/web/')) { res.statusCode = 404; res.end(); return; }
    try {
      const body = await fs.readFile(new URL('.' + path, root));
      res.setHeader('content-type', path.endsWith('.css') ? 'text/css' : 'text/javascript');
      res.end(body);
    } catch { res.statusCode = 404; res.end(); }
  });
  return new Promise(resolve => server.listen(0, '127.0.0.1', () => resolve(server)));
}

test('managers edit MCP connections from the operator view; others only read them', async () => {
  const server = await serve();
  let browser;
  try {
    const {chromium} = await import(process.env.PLAYWRIGHT_MODULE || 'playwright');
    browser = await chromium.launch({executablePath: process.env.CHROMIUM_PATH || '/snap/bin/chromium', headless: true, args: ['--no-sandbox']});
    for (const width of [390, 1280]) {
      for (const manage of [true, false]) {
        const page = await browser.newPage({viewport: {width, height: 900}});
        page.setDefaultTimeout(8000);
        await page.goto('http://127.0.0.1:' + server.address().port + '/?manage=' + (manage ? 1 : 0));
        await page.waitForSelector('.v3-mcp-settings');
        await page.waitForFunction(manage => /Choose the tools|read-only/.test(document.querySelector('[role=status]')?.textContent || '')
          && document.querySelectorAll('.v3-mcp-settings .ab-rows .ab-expandable').length === 2
          && (manage ? !![...document.querySelectorAll('button')].find(b => b.textContent === 'Add HTTPS endpoint') : true), manage);
        // Each connection is a row that opens to its controls (with a note on one someone else added).
        const expand = async index => {
          await page.evaluate(index => {
            document.querySelectorAll('.v3-mcp-settings .ab-rows .ab-expandable')[index].click();
          }, index);
          // The one it closes is gone once it has shrunk.
          await page.waitForFunction(() => !document.querySelector('.ab-row-band[inert]'));
        };
        const counts = () => page.evaluate(() => {
          const buttons = [...document.querySelectorAll('button')];
          const enabled = text => buttons.filter(b => b.textContent === text && !b.disabled).length;
          return {add: enabled('Add HTTPS endpoint'), edit: enabled('Edit connection'),
            notice: document.querySelector('[role=status]').textContent,
            disable: enabled('Disable connection'), remove: enabled('Remove connection'),
            hint: document.body.textContent.includes('Someone else added this connection.'),
            overflow: document.documentElement.scrollWidth > innerWidth};
        });
        let seen = await counts();
        if (manage) {
          await expand(0);
          seen = {...seen, ...await counts()};
          assert.deepEqual([seen.disable, seen.remove, seen.hint], [1, 1, false], `own connection at ${width}px`);
          await expand(1);
          const others = await counts();
          assert.deepEqual([others.edit, others.disable, others.remove, others.hint, others.overflow], [0, 1, 1, true, false],
            `someone else's connection can only be disabled or removed at ${width}px`);
        }
        assert.equal(seen.overflow, false, `no sideways scroll at ${width}px`);
        if (manage) {
          assert.equal(seen.add, 1, `add enabled at ${width}px`);
          assert.equal(seen.edit, 1, `only the caller's own connection is editable at ${width}px`);
          assert.match(seen.notice, /Choose the tools/);
          // Disabling someone else's connection warns first, then sends it unchanged but off.
          const approve = page.locator('dialog[open]').getByRole('button', {name: 'Disable', exact: true});
          await page.getByRole('button', {name: 'Disable connection'}).click();
          await page.getByText('Only the person who added it can enable it again.').waitFor();
          await approve.click();
          await page.waitForFunction(() => window.sent.length === 1);
          assert.deepEqual(await page.evaluate(() => window.sent[0]), {path: '/api/v3/agents/a/mcp/connections/owners', method: 'PUT',
            body: {expected_revision: 1, connection: {name: 'owners', endpoint: 'https://owners.example.com/mcp', enabled: false, allowed_tools: ['read']}}});
        } else {
          assert.deepEqual([seen.add, seen.edit, seen.disable, seen.remove], [0, 0, 0, 0], `nothing editable without manage at ${width}px`);
          assert.match(seen.notice, /read-only/);
          assert.equal(seen.hint, false, `no hint without manage at ${width}px`);
        }
        await page.close();
      }
    }
  } finally {
    await browser?.close();
    server.close();
  }
});
