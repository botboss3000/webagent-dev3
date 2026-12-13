// Open registration: a signed-out visitor gets the app, not the sign-in screen. /app opens the
// onboarding chat with the account section open (offering sign-in), no guest account is made on
// load, and the first send signs in as a guest before creating the chat. Restricted mode is
// covered by signed-out.browser.test.mjs.

import test from 'node:test';
import assert from 'node:assert/strict';
import { createServer } from 'node:http';
import { readFile } from 'node:fs/promises';
import { fileURLToPath } from 'node:url';
import path from 'node:path';

const WEB = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
const { chromium } = await import(process.env.PLAYWRIGHT_MODULE || 'playwright');
const TYPES = { '.html': 'text/html', '.css': 'text/css', '.js': 'text/javascript', '.mjs': 'text/javascript', '.json': 'application/json', '.svg': 'image/svg+xml', '.woff2': 'font/woff2' };
const apiCalls = [];
let guest = false;

const server = createServer(async (request, response) => {
  const url = new URL(request.url, 'http://127.0.0.1');
  const json = (status, body) => { response.writeHead(status, { 'content-type': 'application/json' }); response.end(JSON.stringify(body)); };
  if (url.pathname.startsWith('/api/')) {
    apiCalls.push(`${request.method} ${url.pathname}`);
    if (url.pathname === '/api/v3/auth/setup-status') return json(200, { initialized: true });
    if (url.pathname === '/api/v3/auth/access-mode') return json(200, { access_mode: 'public_registered', guest_access: true, onboarding_agent: 'shared_default' });
    if (url.pathname === '/api/v3/auth/guest-login') { guest = true; return json(200, { ok: true }); }
    if (url.pathname === '/api/v3/auth/me') return guest ? json(200, { user: 'guest-1', role: 'guest', csrf_token: 't' }) : json(401, { error: 'Sign in required' });
    return json(401, { error: 'Sign in required' });
  }
  try {
    const rel = url.pathname === '/' || url.pathname === '/app' ? '/web/index.html' : url.pathname;
    const file = path.resolve(WEB, '..', '.' + rel);
    if (!file.startsWith(WEB + path.sep)) throw Error('outside');
    response.writeHead(200, { 'content-type': TYPES[path.extname(file)] || 'application/octet-stream' });
    response.end(await readFile(file));
  } catch {
    response.writeHead(404);
    response.end('{}');
  }
});
await new Promise((resolve) => server.listen(0, '127.0.0.1', resolve));
const browser = await chromium.launch({ headless: true, executablePath: process.env.CHROMIUM_PATH, args: ['--no-sandbox'] });
test.after(async () => { await browser.close(); await new Promise((resolve) => server.close(resolve)); });

for (const viewport of [{ name: 'phone', width: 390, height: 844 }, { name: 'desktop', width: 1280, height: 720 }]) {
  test(`open mode, signed out at ${viewport.name} width: onboarding chat, account section open, guest made on first send`, async () => {
    guest = false;
    apiCalls.length = 0;
    const page = await browser.newPage({ viewport });
    page.setDefaultTimeout(8000);
    await page.goto(`http://127.0.0.1:${server.address().port}/app`);
    await page.locator('#boot-curtain').waitFor({ state: 'detached' });
    assert.equal(await page.locator('#app-restricted-overlay').count(), 0, 'no sign-in screen');
    assert.match(new URL(page.url()).hash, /^#\/chat$/);
    await page.getByRole('button', { name: 'Sign in or create account' }).waitFor();
    assert.equal(await page.locator('#account-panel').isVisible(), true, 'the account section starts open');
    const field = page.locator('.composer-input:visible').first();
    await field.waitFor();
    assert.equal(apiCalls.includes('POST /api/v3/auth/guest-login'), false, 'opening the app makes no guest');
    await field.fill('Hello');
    await page.locator('.composer-btn-send:visible').first().click();
    await page.waitForFunction(() => window.__webagentSignedOut === null);
    assert.equal(apiCalls.filter((call) => call === 'POST /api/v3/auth/guest-login').length, 1, 'the first send makes one guest');
    await page.close();
  });
}
