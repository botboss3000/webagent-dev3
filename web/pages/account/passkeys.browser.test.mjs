// Manage account, Password and Authentication, while passkeys are not offered
// (docs/roadmap/passkey-sign-in.md): no passkeys part for an account without one; an account that has one can rename or remove it, not add another.
import test from 'node:test';
import assert from 'node:assert/strict';
import { createServer } from 'node:http';
import { readFile } from 'node:fs/promises';
import { fileURLToPath } from 'node:url';
import path from 'node:path';

const WEB = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '../..');
const { chromium } = await import(process.env.PLAYWRIGHT_MODULE || 'playwright');
const server = createServer(async (request, response) => {
  const { pathname } = new URL(request.url, 'http://127.0.0.1');
  if (pathname === '/') { response.writeHead(200, { 'content-type': 'text/html' }); response.end('<!doctype html><section id="host"></section>'); return; }
  try {
    const file = path.resolve(WEB, '..', '.' + pathname);
    if (!file.startsWith(WEB + path.sep)) throw Error('outside');
    const body = await readFile(file);
    response.writeHead(200, { 'content-type': file.endsWith('.js') ? 'text/javascript' : 'text/css' });
    response.end(body);
  } catch { response.writeHead(404); response.end(); }
});
await new Promise((resolve) => server.listen(0, '127.0.0.1', resolve));
const browser = await chromium.launch({ headless: true, executablePath: process.env.CHROMIUM_PATH, args: ['--no-sandbox'] });
test.after(async () => { await browser.close(); await new Promise((resolve) => server.close(resolve)); });

for (const width of [390, 1280]) {
  test(`Passkeys part at ${width}px: no way to add one, existing ones stay manageable`, { timeout: 30000 }, async () => {
    const page = await browser.newPage({ viewport: { width, height: 800 } });
    await page.goto(`http://127.0.0.1:${server.address().port}/`);
    const mount = (passkeys) => page.evaluate(async (list) => {
      const { mountPasskeys } = await import('/web/pages/account/passkeys.js');
      const host = document.getElementById('host');
      host.replaceChildren(); host.hidden = false;
      const request = async (route) => (route === '/auth/passkeys' ? { passkeys: list } : { passkeys: list.length, totp: false });
      const draw = mountPasskeys(host, { request }, { gone: () => false, reload: () => draw(), show() {}, adopt: (data) => data });
      await draw();
      return { hidden: host.hidden, buttons: [...host.querySelectorAll('button')].map((button) => button.textContent) };
    }, passkeys);
    assert.deepEqual(await mount([]), { hidden: true, buttons: [] }, 'no passkey: nothing shown');
    assert.deepEqual(await mount([{ id: 'one', label: 'Laptop', created_at: 1 }]), { hidden: false, buttons: ['Rename', 'Remove'] });
    await page.close();
  });
}
