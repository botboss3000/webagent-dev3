// Browser fixture: the preview card. The real artifact-element.js runs with an element that asks
// for a preview; the preview must open in a new tab at the other address, only after the app's
// own Open button, with no way back to the chat page, and the chat page must stay as it is.

import test from 'node:test';
import assert from 'node:assert/strict';
import { createServer } from 'node:http';
import { readFile } from 'node:fs/promises';
import { fileURLToPath } from 'node:url';
import path from 'node:path';

const WEB = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..', '..');
const NOT_SET_UP = "Page previews aren't set up yet. An administrator needs to connect the preview address first.";
// The press that asks for another option: the second of the two in a row.
const SECOND = 6;
const SID = '00000000-0000-4000-8000-000000000001';
const PAGE = `<!doctype html><meta charset="utf-8"><meta name="viewport" content="width=device-width">
<link rel="stylesheet" href="/web/chat/controls/artifacts-chip.css">
<link rel="stylesheet" href="/web/components/expand-list/expand-list.css"><style>:root { --accent: red }</style><body><div class="expand-list"></div>
<script type="module">
import { elementFrame } from '/web/chat/controls/artifact-element.js';
document.querySelector('.expand-list').append(elementFrame({ id: 'card', title: 'A', element: { scope: 'shared', name: 'toggle' }, params: {} }, '${SID}', () => {}));
</script>`;
const ELEMENT = `<!doctype html><button style="width:200px;height:60px">Switch</button><p></p><script>
addEventListener('message', event => { document.querySelector('p').textContent = event.data.error || ''; });
let presses = 0;
document.querySelector('button').onclick = () => { presses += 1; parent.postMessage({ webagent: 1, id: presses, type: 'preview.set', variant: presses === ${SECOND} ? 'option-b' : 'option-a' }, '*'); };
</script>`;

function serve(answer) {
  const server = createServer(answer);
  return new Promise((resolve) => server.listen(0, '127.0.0.1', () => resolve({ server, port: server.address().port })));
}

test('a preview opens in its own tab at the preview address after Open', async () => {
  const asked = [];
  let refuse = false, own = false, seconds = 120, wait = 0;
  const other = await serve((_request, response) => {
    response.writeHead(200, { 'content-type': 'text/html' }); response.end('<title>preview</title>preview');
  });
  const app = await serve(async (request, response) => {
    const url = new URL(request.url, 'http://127.0.0.1');
    const send = (type, body, status = 200) => { response.writeHead(status, { 'content-type': type }); response.end(body); };
    if (url.pathname === '/') return send('text/html', PAGE);
    if (url.pathname === '/api/v3/auth/me') return send('application/json', '{"csrf_token":"fixture"}');
    if (url.pathname.endsWith('/page-preview')) {
      let body = ''; for await (const part of request) body += part;
      const link = JSON.stringify({ url: `http://localhost:${other.port}/open?pass=x`, expires_in: seconds });
      const held = wait; wait = 0;
      if (held) await new Promise((resolve) => setTimeout(resolve, held));
      asked.push({ method: request.method, token: request.headers['x-csrf-token'], body: JSON.parse(body) });
      if (refuse) return send('text/plain', NOT_SET_UP, 404);
      if (own) return send('application/json', JSON.stringify({ url: `http://127.0.0.1:${app.port}/app`, expires_in: 120 }));
      return send('application/json', link);
    }
    if (url.pathname.endsWith('/frame')) return send('text/html', ELEMENT);
    if (url.pathname.includes('/ui-elements/')) return send('application/json', '{"bridge":{"routes":[]}}');
    try {
      const file = path.join(WEB, '..', path.normalize(url.pathname));
      if (!file.startsWith(WEB)) throw new Error('outside');
      return send(file.endsWith('.js') ? 'text/javascript' : 'text/css', await readFile(file));
    } catch { return send('text/plain', '', 404); }
  });
  const { chromium } = await import(process.env.PLAYWRIGHT_MODULE || 'playwright');
  const browser = await chromium.launch({ headless: true, executablePath: process.env.CHROMIUM_PATH, args: ['--no-sandbox'] });
  try {
    for (const viewport of [{ width: 390, height: 844 }, { width: 1440, height: 900 }]) {
      asked.length = 0; refuse = false; own = false;
      const context = await browser.newContext({ viewport });
      const page = await context.newPage();
      await page.goto(`http://127.0.0.1:${app.port}/`);
      const press = () => page.frameLocator('iframe').getByRole('button').click();
      const strip = page.locator('.artifact-element-countdown');
      // The element alone opens nothing.
      await press();
      await strip.getByRole('button', { name: 'Open' }).waitFor();
      assert.equal(context.pages().length, 1);
      assert.ok(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth));
      await strip.getByRole('button', { name: 'Cancel' }).click();
      assert.equal(context.pages().length, 1);
      asked.length = 0;
      await press();
      const [tab] = await Promise.all([context.waitForEvent('page'), strip.getByRole('button', { name: 'Open' }).click()]);
      await tab.waitForURL(`http://localhost:${other.port}/**`);
      assert.equal(await tab.evaluate(() => window.opener), null);
      assert.deepEqual(asked, [{ method: 'POST', token: 'fixture', body: { variant: 'option-a', source_session: SID } }]);
      assert.equal(new URL(page.url()).pathname, '/');
      await tab.close();
      // A refusal is told in plain words, with no Open button and no tab.
      refuse = true;
      // By keyboard here: the switch shows its own focus ring.
      await page.locator('.artifact-element').focus();
      await page.keyboard.press('Tab');
      const toggle = page.frameLocator('iframe').getByRole('button');
      assert.equal(await toggle.evaluate((node) => node.matches(':focus-visible')), true);
      await page.keyboard.press('Enter');
      const reason = page.frameLocator('iframe').locator('p');
      await reason.getByText(NOT_SET_UP, { exact: true }).waitFor();
      // Only the element tells it, and nothing draws a focus ring around the whole card.
      assert.equal(await page.locator('.artifact-element-status').isVisible(), false);
      const focused = await page.evaluate(() => [document.activeElement.className, getComputedStyle(document.activeElement).outlineStyle]);
      assert.deepEqual(focused, ['artifact-element', 'none']);
      assert.equal(await strip.isVisible(), false);
      // Nor is a link to the app's own address ever offered.
      refuse = false; own = true;
      await press();
      await reason.getByText('The preview has a wrong address.').waitFor();
      assert.equal(await strip.isVisible(), false);
      assert.equal(context.pages().length, 1);
      // Two presses in a row leave one Open button, also when the first answer comes last.
      own = false; asked.length = 0; wait = 400;
      await press();
      await press();
      await strip.getByRole('button', { name: 'Open' }).waitFor();
      await page.waitForTimeout(600);
      assert.equal(asked.length, 2);
      assert.equal(await strip.getByRole('button', { name: 'Open' }).count(), 1);
      assert.match(await strip.textContent(), /option-b/);
      assert.equal(await page.locator('.artifact-element-status').isVisible(), false);
      // A link that ends takes its Open button with it.
      seconds = 11;
      await press();
      await page.getByText('The link has ended. Press the switch again.').waitFor();
      assert.equal(await strip.isVisible(), false);
      seconds = 120;
      // A blocked tab is explained.
      await page.evaluate(() => { window.open = () => null; });
      await press();
      await strip.getByRole('button', { name: 'Open' }).click();
      await page.getByText('The browser blocked the new tab.').waitFor();
      await context.close();
    }
  } finally {
    await browser.close(); app.server.close(); other.server.close();
  }
});
