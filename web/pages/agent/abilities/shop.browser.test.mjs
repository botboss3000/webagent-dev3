// The Shop connection form: a key typed for one shop software is never sent for the other.
// The real page module runs; only the backend responses are fixtures.
import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs/promises';
import http from 'node:http';

const root = new URL('../../../../', import.meta.url);
const html = `<!doctype html><html><body><div id="host"></div><script type="module" src="/fixture.js"></script></body></html>`;
const fixture = `
import {buildShopControls} from '/web/pages/agent/abilities/shop.js';
const sent = [];
const request = async (path, method = 'GET', body) => {
  if (method === 'PUT') { sent.push(structuredClone(body)); return {revision: 2, can_edit: true, connection: body.connection}; }
  return {revision: 1, can_edit: true, connection: null};
};
window.fixture = {sent};
document.getElementById('host').append(buildShopControls({ability: {id: 'shop'}, request, scope: '/api/v3/agents/a', canManage: true, levelId: 'operator'}));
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

test('the connection can be edited with a level picked, and switching the software empties the key fields', async () => {
  const server = await serve();
  let browser;
  try {
    const {chromium} = await import(process.env.PLAYWRIGHT_MODULE || 'playwright');
    browser = await chromium.launch({executablePath: process.env.CHROMIUM_PATH || '/snap/bin/chromium', headless: true, args: ['--no-sandbox']});
    for (const width of [390, 1280]) {
      const page = await browser.newPage({viewport: {width, height: 900}});
      page.setDefaultTimeout(8000);
      await page.goto('http://127.0.0.1:' + server.address().port + '/');
      await page.waitForSelector('select');
      const seen = await page.evaluate(async () => {
        const [kind] = document.querySelectorAll('select');
        await new Promise(resolve => setTimeout(resolve, 100));
        const field = name => document.querySelector(`input[aria-label="${name}"]`);
        const locked = [kind, field('Shopify client secret')].map(e => e.disabled);
        field('Shopify client ID').value = 'shopify-id';
        field('Shopify client secret').value = 'shopify-secret';
        kind.value = 'woocommerce';
        kind.dispatchEvent(new Event('change'));
        const emptied = [field('WooCommerce consumer key').value, field('WooCommerce consumer secret').value];
        const hint = field('WooCommerce consumer secret').closest('.ac-gate-param').textContent;
        field('Shop address').value = 'https://mugs.example.com';
        [...document.querySelectorAll('button')].find(b => b.textContent === 'Save connection').click();
        await new Promise(resolve => setTimeout(resolve, 100));
        return {locked, emptied, hint, sent: window.fixture.sent};
      });
      // The real page always has a level picked (Operator by default); it must not lock the form.
      assert.deepEqual(seen.locked, [false, false], `width ${width}: editable with a level picked`);
      assert.deepEqual(seen.emptied, ['', ''], `width ${width}`);
      assert.match(seen.hint, /both or neither/, `width ${width}`);
      assert.equal(seen.sent.length, 1, `width ${width}`);
      assert.equal(seen.sent[0].connection.kind, 'woocommerce');
      assert.equal(seen.sent[0].client_id, undefined, `width ${width}: no key sent`);
      assert.equal(seen.sent[0].client_secret, undefined, `width ${width}: no secret sent`);
      await page.close();
    }
  } finally {
    await browser?.close();
    server.close();
  }
});
