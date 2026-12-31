// A signed-out visitor sees the sign-in screen and nothing else: the shell does not boot, the sidebar
// and pages never draw, and the only API calls are the three the sign-in gate itself makes. Ported
// from the old signed-out boot test (root, /app, a stale bookmark and a module deep link, at phone and
// desktop width) onto web/shell/sign-in.

import test from 'node:test';
import assert from 'node:assert/strict';
import { createServer } from 'node:http';
import { readFile } from 'node:fs/promises';
import { fileURLToPath } from 'node:url';
import path from 'node:path';

const WEB = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
const { chromium } = await import(process.env.PLAYWRIGHT_MODULE || 'playwright');
const TYPES = { '.html': 'text/html', '.css': 'text/css', '.js': 'text/javascript', '.mjs': 'text/javascript', '.json': 'application/json', '.svg': 'image/svg+xml', '.woff2': 'font/woff2' };
const GATE_CALLS = new Set(['/api/v3/auth/setup-status', '/api/v3/auth/me', '/api/v3/auth/passkeys/login/options']);
const apiCalls = [];
const registerBodies = [];

const server = createServer(async (request, response) => {
  const url = new URL(request.url, 'http://127.0.0.1');
  const json = (status, body) => { response.writeHead(status, { 'content-type': 'application/json' }); response.end(JSON.stringify(body)); };
  if (url.pathname.startsWith('/api/')) {
    apiCalls.push(url.pathname);
    if (url.pathname === '/api/v3/auth/setup-status') return json(200, { initialized: true });
    if (url.pathname === '/api/v3/auth/access-mode') return json(200, { guest_access: false });
    if (url.pathname === '/api/v3/auth/register') {
      let body = '';
      for await (const chunk of request) body += chunk;
      registerBodies.push(JSON.parse(body || '{}'));
      return json(200, { pending_approval: true });
    }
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

const ROUTES = ['/', '/app', '/app?tab=agents&agentView=identity&appView=files&agent=shared_default', '/app#/agents/shared_default/dashboard', '/app#/admin/dashboard', '/app?tab=automation'];

for (const viewport of [{ name: 'phone', width: 390, height: 844 }, { name: 'desktop', width: 1280, height: 720 }]) {
  test(`signed out at ${viewport.name} width: sign-in screen only, no shell, no protected requests`, async () => {
    const page = await browser.newPage({ viewport });
    page.setDefaultTimeout(8000);
    const errors = [];
    page.on('pageerror', (error) => errors.push(error.message));
    for (const route of ROUTES) {
      apiCalls.length = 0;
      await page.goto(`http://127.0.0.1:${server.address().port}${route}`);
      await page.getByRole('button', { name: 'Sign in', exact: true }).waitFor();
      await page.locator('#boot-curtain').waitFor({ state: 'detached', timeout: 3000 });
      assert.equal(await page.locator('#app-restricted-overlay').isVisible(), true, route);
      assert.equal(await page.locator('#sidebar-nav .nav-item').count(), 0, `${route}: the sidebar never draws`);
      await page.getByRole('button', { name: 'Sign in', exact: true }).click();
      await page.getByRole('textbox', { name: 'Username', exact: true }).waitFor();
      assert.equal(await page.getByLabel('Password', { exact: true }).isVisible(), true);
      const extra = [...new Set(apiCalls)].filter((call) => !GATE_CALLS.has(call) && call !== '/api/v3/auth/access-mode');
      assert.deepEqual(extra, [], `${route}: only the gate's own calls are made`);
      assert.deepEqual(errors, []);
    }
    // Create account: the password twice, no display name; different passwords send nothing.
    registerBodies.length = 0;
    const repeat = page.getByLabel('Repeat password', { exact: true });
    assert.equal(await repeat.isVisible(), false, 'signing in asks for one password');
    assert.equal(await page.locator('#passkey-login').isVisible(), false, 'the passkey button is hidden');
    await page.locator('#register-toggle').click();
    assert.equal(await page.locator('#passkey-login').isVisible(), false);
    assert.equal(await page.getByLabel('Display name').count(), 0, 'no display name is asked for');
    const typed = ['fixture', 'words'].join('-');
    await page.getByLabel('Username', { exact: true }).fill('new-person');
    const inputPassword = page.getByLabel('Password', { exact: true });
    await inputPassword.fill(typed);
    // The difference shows while typing, before any press, and clears once they match.
    const differ = page.getByText('The two passwords do not match.');
    assert.equal(await differ.count(), 0, 'nothing is said before the second password is typed');
    await repeat.pressSequentially(typed.slice(0, 1));
    await differ.waitFor();
    await repeat.pressSequentially(typed.slice(1));
    await differ.waitFor({ state: 'detached' });
    await inputPassword.press('End');
    await inputPassword.press('x');
    await differ.waitFor();
    await inputPassword.fill(typed);
    await repeat.fill('other-words');
    await page.locator('#login-submit').click();
    await page.getByText('The two passwords do not match.').waitFor();
    assert.equal(registerBodies.length, 0, 'different passwords send nothing');
    if (process.env.OUT) await page.screenshot({ path: `${process.env.OUT}/full-${viewport.name}.png` });
    await repeat.fill(typed);
    await page.locator('#login-submit').click();
    await page.getByText('Account created and waiting for administrator approval.').waitFor();
    assert.deepEqual(registerBodies, [{ username: 'new-person', password: typed }]);
    await page.locator('#register-toggle').click();
    assert.equal(await repeat.isVisible(), false, 'back at sign in the second password is gone');
    await page.close();
  });

  test(`the website widget's sign-up popup opens on Create account at ${viewport.name} width`, async () => {
    const page = await browser.newPage({ viewport });
    page.setDefaultTimeout(8000);
    await page.goto(`http://127.0.0.1:${server.address().port}/app?embed_auth=signup`);
    await page.getByLabel('Repeat password', { exact: true }).waitFor();
    assert.equal(await page.locator('#login-submit').innerText(), 'Create account');
    assert.equal(await page.getByLabel('Username', { exact: true }).isVisible(), true);
    await page.goto(`http://127.0.0.1:${server.address().port}/app?embed_auth=connect`);
    await page.getByRole('button', { name: 'Sign in', exact: true }).click();
    assert.equal(await page.getByLabel('Repeat password', { exact: true }).isVisible(), false, 'signing in keeps the sign-in form');
    await page.close();
  });
}
