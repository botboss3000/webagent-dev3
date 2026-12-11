// Chat configurator rows in a real browser: in a real chat, a manager gets one row that opens the
// Identity → Chat configurator page (no reload) and someone the overlay refuses gets none; in the mock
// chat (data-chat-preview) the rows are Back to settings and Show a panel, whose list names every panel.
import http from 'node:http';
import fs from 'node:fs/promises';
import path from 'node:path';
import assert from 'node:assert/strict';
const { chromium } = await import(process.env.PLAYWRIGHT_MODULE || 'playwright');
const root = path.resolve(new URL('../../../..', import.meta.url).pathname);
const server = http.createServer(async (req, res) => {
  try {
    const u = new URL(req.url, 'http://localhost').pathname;
    if (u === '/app') {
      res.setHeader('content-type', 'text/html');
      res.end('<!doctype html><meta name="viewport" content="width=device-width,initial-scale=1">'
        + '<div data-chat-mount="desktop|a" data-chat-agent="a"><section data-session="s1"></section></div><main id="host"></main>');
      return;
    }
    const file = path.resolve(root, '.' + u);
    if (!file.startsWith(path.join(root, 'web') + '/')) throw Error('outside');
    res.setHeader('content-type', file.endsWith('.css') ? 'text/css' : 'text/javascript');
    res.end(await fs.readFile(file));
  } catch { res.statusCode = 404; res.end('missing'); }
});
await new Promise((resolve) => server.listen(0, '127.0.0.1', resolve));
let browser;
try {
  browser = await chromium.launch({ headless: true, executablePath: process.env.CHROMIUM_PATH, args: ['--no-sandbox'] });
  const page = await browser.newPage({ viewport: { width: 390, height: 844 } });
  page.setDefaultTimeout(6000);
  const errors = [];
  page.on('pageerror', (error) => errors.push(error.message));
  await page.addInitScript(() => {
    const real = window.fetch.bind(window);
    window.manager = true;
    window.fetch = async (url, init = {}) => {
      const target = String(url);
      if (target.startsWith('/api/v3/agents/a/chat-config/web')) {
        return new Response(window.manager ? '{"revision":1,"overlay":{}}' : '{"error":"not found"}',
          { status: window.manager ? 200 : 404, headers: { 'content-type': 'application/json' } });
      }
      return real(url, init);
    };
  });
  await page.goto(`http://127.0.0.1:${server.address().port}/app`);
  const result = await page.evaluate(async () => {
    const { panelItem } = await import('/web/chat/controls/chat-configurator/chat-configurator.js');
    const surface = document.querySelector('[data-session]');
    const host = document.getElementById('host');
    let closed = 0;
    const context = { surface, close: () => { closed += 1; }, push: (title, body) => host.replaceChildren(body) };
    const out = {};
    // A real chat, for a manager: one row; it opens the page in place.
    let hashes = 0;
    window.addEventListener('hashchange', () => { hashes += 1; });
    const row = await panelItem(context);
    out.label = row?.querySelector('.chat-options-row-label').textContent;
    row?.click();
    out.hash = location.hash;
    out.section = new URL(location.href).searchParams.get('identitySection');
    out.hashes = hashes;
    out.closed = closed;
    // Someone the overlay refuses: no row.
    window.manager = false;
    out.refused = await panelItem(context);
    // The mock chat: Back to settings and Show a panel.
    document.querySelector('[data-chat-mount]').dataset.chatPreview = '1';
    const rows = await panelItem(context);
    out.preview = rows.map((item) => item.querySelector('.chat-options-row-label').textContent);
    out.value = rows[1].querySelector('.chat-options-row-value').textContent;
    rows[1].click();
    out.panels = [...host.querySelectorAll('.option-name')].map((item) => item.textContent);
    return out;
  });
  assert.equal(result.label, 'Chat configurator');
  assert.equal(result.hash, '#/agents/a/identity');
  assert.equal(result.section, 'chat-configurator');
  assert.equal(result.hashes, 1, 'the app routes it without a reload');
  assert.equal(result.closed, 1, 'Chat options closes');
  assert.equal(result.refused, null);
  assert.deepEqual(result.preview, ['Back to settings', 'Show a panel']);
  assert.equal(result.value, 'None');
  assert.deepEqual(result.panels, ['None', 'Tool approval', 'Messaging approval', 'Run waiting for someone else', 'Credential request',
    'Site access request', 'Git access request', 'Git access removal', 'Agent question', 'Agent form', 'Host request', 'Sign-in panel',
    'Run recovery', 'Failed run', 'Message not sent', 'Empty chat']);
  assert.deepEqual(errors, []);
  await page.close();
} finally {
  await browser?.close();
  server.close();
}
