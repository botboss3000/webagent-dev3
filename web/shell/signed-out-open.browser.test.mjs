// Open registration: a signed-out visitor gets the same app as a member, not the sign-in screen.
// The account section starts open with a sign-in form that signs in there (no full-page screen),
// Session Management is not shown, no guest account is made on load, and on desktop the first send
// in the chat column signs in as a guest. Restricted mode is covered by signed-out.browser.test.mjs.

import test from 'node:test';
import assert from 'node:assert/strict';
import { createServer } from 'node:http';
import { readFile } from 'node:fs/promises';
import { generateKeyPairSync, randomBytes } from 'node:crypto';
import { fileURLToPath } from 'node:url';
import path from 'node:path';

const WEB = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
const { chromium } = await import(process.env.PLAYWRIGHT_MODULE || 'playwright');
const TYPES = { '.html': 'text/html', '.css': 'text/css', '.js': 'text/javascript', '.mjs': 'text/javascript', '.json': 'application/json', '.svg': 'image/svg+xml', '.woff2': 'font/woff2' };
const apiCalls = [];
let guest = false;
const guestBodies = [];
// A passkey as the second step after a password (a virtual authenticator holds its key).
const CREDENTIAL = randomBytes(16);
const b64url = (bytes) => Buffer.from(bytes).toString('base64url');
const secondSteps = [];

const server = createServer(async (request, response) => {
  const url = new URL(request.url, 'http://127.0.0.1');
  const json = (status, body) => { response.writeHead(status, { 'content-type': 'application/json' }); response.end(JSON.stringify(body)); };
  if (url.pathname.startsWith('/api/')) {
    apiCalls.push(`${request.method} ${url.pathname}`);
    if (url.pathname === '/api/v3/auth/setup-status') return json(200, { initialized: true });
    if (url.pathname === '/api/v3/auth/access-mode') return json(200, { access_mode: 'public_registered', guest_access: true, onboarding_agent: 'shared_default' });
    if (url.pathname === '/api/v3/auth/guest-login') {
      let body = '';
      for await (const chunk of request) body += chunk;
      guestBodies.push(JSON.parse(body || '{}'));
      // An agent at its own daily guest cap: the server's busy answer.
      if (guestBodies.at(-1).agent === 'agent-busy') return json(503, { error: 'This agent is busy, try later' });
      guest = true;
      return json(200, { ok: true });
    }
    if (url.pathname === '/api/v3/auth/login') {
      let body = '';
      for await (const chunk of request) body += chunk;
      if (JSON.parse(body || '{}').username === 'passkey-owner') return json(200, { second_factor: true, step: 'step-1', methods: ['passkey'] });
      return json(401, { error: 'Sign in required' });
    }
    if (url.pathname === '/api/v3/auth/login/second-factor/passkey-options') {
      return json(200, { publicKey: { challenge: b64url(randomBytes(32)), rpId: 'localhost', timeout: 60000, userVerification: 'discouraged', allowCredentials: [{ type: 'public-key', id: b64url(CREDENTIAL) }] } });
    }
    if (url.pathname === '/api/v3/auth/login/second-factor') {
      let body = '';
      for await (const chunk of request) body += chunk;
      secondSteps.push(JSON.parse(body || '{}'));
      return json(200, { ok: true });
    }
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
// No step may wait for ever: a page or browser call outlives Playwright's default timeouts when a
// passkey request is still open, and the server's runner then stops the whole stage unnamed.
const within = (promise, ms, what) => Promise.race([promise, new Promise((_, reject) => setTimeout(() => reject(new Error(`${what} took over ${ms} ms`)), ms).unref())]);
// End any open passkey request (leaving the page cancels it), then close the page, bounded.
const closePage = async (page) => {
  await within(page.goto('about:blank'), 5000, 'leaving the page').catch(() => {});
  await within(page.close(), 5000, 'closing the page').catch(() => {});
};
const LIMIT = { timeout: 30000 };
test.after(async () => {
  await within(browser.close(), 10000, 'closing the browser').catch(() => {});
  server.closeAllConnections();
  await within(new Promise((resolve) => server.close(resolve)), 5000, 'closing the server').catch(() => {});
});

// A shared WebAgent link names its agent: the shell opens that agent's chat (the server decides access).
test('a shared /app#/chat/<agent> link opens that agent\'s chat', LIMIT, async () => {
  guest = false;
  const page = await browser.newPage({ viewport: { width: 390, height: 844 } });
  page.setDefaultTimeout(8000);
  await page.goto(`http://127.0.0.1:${server.address().port}/app#/chat/agent-shared`);
  await page.locator('#boot-curtain').waitFor({ state: 'detached' });
  assert.equal(await page.evaluate(() => window.__webagentChatAgent), 'agent-shared');
  await closePage(page);
});

for (const viewport of [{ name: 'phone', width: 390, height: 844 }, { name: 'desktop', width: 1280, height: 720 }]) {
  test(`open mode, signed out at ${viewport.name} width: member app, sign-in form in the account section, guest made on first send`, LIMIT, async () => {
    guest = false;
    apiCalls.length = 0;
    const page = await browser.newPage({ viewport });
    page.setDefaultTimeout(8000);
    await page.goto(`http://127.0.0.1:${server.address().port}/app`);
    await page.locator('#boot-curtain').waitFor({ state: 'detached' });
    assert.equal(await page.locator('#app-restricted-overlay').count(), 0, 'no sign-in screen');
    assert.notEqual(new URL(page.url()).hash, '#/chat', 'the visitor starts on the member start page');
    assert.equal(await page.locator('#sidebar-nav').getByText('Session Management').count(), 1, 'Session Management shows with no sessions');
    assert.equal(await page.locator('#sidebar-nav').getByText('All sessions').count(), 1, 'All sessions shows with no sessions');
    assert.equal(await page.locator('#sidebar-nav').getByText('Administrator', { exact: true }).count(), 0, 'no Administrator group for visitors');
    assert.equal(await page.locator('#account-panel').isVisible(), true, 'the account section starts open');
    // At phone width the sidebar is a drawer: the visitor opens it to reach the sign-in form.
    if (viewport.name === 'phone') await page.click('#sidebar-button');
    // The sign-in form is the shared config form: stacked rows directly on the account panel, no list frame, no row hover and no unsaved-changes note.
    const form = page.locator('#account-panel .account-sign-in');
    assert.equal(await form.locator('.cfr-stage').count(), 1, 'the rows sit directly on the sign-in stage');
    assert.equal(await form.locator('.account-panel-label').count(), 0, 'no Sign in heading above the fields');
    const buttons = await form.evaluate((el) => {
      const box = el.getBoundingClientRect();
      return [...el.querySelectorAll('.cfr-form-bar .ac-btn-primary, .account-sign-in-toggle')].map((button) => {
        const rect = button.getBoundingClientRect();
        return {
          text: button.textContent,
          inside: rect.left >= box.left - 0.5 && rect.right <= box.right + 0.5,
          padding: getComputedStyle(button).paddingLeft,
        };
      });
    });
    assert.deepEqual(buttons.map((button) => button.text), ['Sign in', 'Create an account'], 'the two buttons sit below the fields');
    assert.equal(buttons.every((button) => button.inside), true, 'both buttons fit the sidebar width');
    assert.deepEqual(buttons.map((button) => button.padding), ['8px', '8px'], 'the buttons use the reduced inner padding');
    assert.equal(await form.locator('.ac-list').count(), 0, 'the sign-in form has no bordered list');
    // Sign in with a passkey sits in the same form wherever the browser has passkeys.
    const passkeys = await page.evaluate(() => typeof window.PublicKeyCredential === 'function' && !!navigator.credentials && window.isSecureContext);
    const passkey = form.locator('.account-sign-in-passkey');
    assert.equal(await passkey.count(), 1, 'one passkey button');
    assert.equal(await passkey.isVisible(), passkeys, 'shown exactly where passkeys work');
    if (passkeys) {
      const fits = await passkey.evaluate((button) => {
        const box = button.closest('.account-sign-in').getBoundingClientRect();
        const rect = button.getBoundingClientRect();
        return rect.left >= box.left - 0.5 && rect.right <= box.right + 0.5;
      });
      assert.equal(fits, true, 'the passkey button fits the sidebar width');
    }
    // Opening the page asks the server for no passkey challenge: one is asked only on a press.
    assert.equal(apiCalls.includes('POST /api/v3/auth/passkeys/login/options'), false, 'no passkey request on page open');
    assert.equal(await form.locator('.cfr-row.cfr-stacked').count(), 3, 'three stacked rows');
    assert.equal(await form.locator('.cfr-row.cfr-no-hover').count(), 3, 'row hover is off');
    const inputs = form.locator('.cfr-row:not([hidden]) input');
    await inputs.nth(0).fill('someone');
    await inputs.nth(1).fill('wrong-password');
    assert.equal(await inputs.nth(1).getAttribute('type'), 'password');
    assert.equal(await form.locator('.cfr-form-state').textContent(), '', 'no unsaved-changes note');
    assert.equal(await form.locator('.cfr-form-bar .ac-btn-primary').isDisabled(), false, 'Sign in is ready after typing');
    // A sign-in warns first that this browser's guest chats stay behind; nothing is sent yet.
    assert.equal(apiCalls.includes('POST /api/v3/auth/login'), false, 'typing sends nothing');
    await form.locator('.cfr-form-bar .ac-btn-primary').click();
    await form.getByText('Your guest chats stay on this guest account').waitFor();
    assert.equal(apiCalls.includes('POST /api/v3/auth/login'), false, 'the first click only warns');
    await form.locator('.cfr-form-bar .ac-btn-primary').click();
    await form.getByText('Incorrect username or password').waitFor();
    assert.equal(apiCalls.includes('POST /api/v3/auth/login'), true, 'the second click signs in');
    // Create account shares the same plain form and rows.
    await form.locator('.account-sign-in-toggle').click();
    assert.equal(await form.locator('.cfr-stage').getAttribute('aria-label'), 'Create account');
    assert.equal(await form.locator('.account-panel-label').count(), 0, 'no Create account heading above the fields');
    assert.equal(await form.locator('.cfr-stage').count(), 1, 'Create account keeps the plain stage');
    assert.equal(await form.locator('.ac-list').count(), 0, 'Create account has no bordered list');
    assert.equal(await form.locator('.cfr-row.cfr-no-hover').count(), 3, 'Create account rows have no hover');
    assert.equal(await form.locator('.cfr-row:not([hidden])').count(), 3, 'Create account shows the display-name row');
    await form.locator('.account-sign-in-toggle').click();
    assert.equal(await form.locator('.cfr-stage').getAttribute('aria-label'), 'Sign in');
    assert.equal(await page.locator('#app-restricted-overlay').count(), 0, 'signing in never opens the full-page screen');
    if (viewport.name === 'phone') { await closePage(page); return; }
    const field = page.locator('#chat-panel .composer-input').first();
    await field.waitFor();
    assert.equal(apiCalls.includes('POST /api/v3/auth/guest-login'), false, 'opening the app makes no guest');
    await field.fill('Hello');
    await page.locator('#chat-panel .composer-btn-send').first().click();
    await page.waitForFunction(() => window.__webagentSignedOut === null);
    // The sidebar refreshes for the new guest without a reload.
    await page.waitForFunction(() => document.getElementById('account-role')?.textContent === 'Guest account');
    assert.equal(apiCalls.filter((call) => call === 'POST /api/v3/auth/guest-login').length, 1, 'the first send makes one guest');
    await closePage(page);
  });
}

// The passkey button signs in too, so its first press only warns that guest chats stay behind,
// and sends nothing; the second press asks for the challenge.
test('the sidebar passkey button warns first and asks nothing on page open', LIMIT, async () => {
  guest = false;
  apiCalls.length = 0;
  const page = await browser.newPage({ viewport: { width: 1280, height: 720 } });
  page.setDefaultTimeout(8000);
  await page.goto(`http://127.0.0.1:${server.address().port}/app`);
  await page.locator('#boot-curtain').waitFor({ state: 'detached' });
  const form = page.locator('#account-panel .account-sign-in');
  const passkey = form.locator('.account-sign-in-passkey');
  if (!(await passkey.isVisible())) { await closePage(page); return; }
  const options = 'POST /api/v3/auth/passkeys/login/options';
  assert.equal(apiCalls.includes(options), false, 'no passkey request on page open');
  await passkey.click();
  await form.getByText('Press Sign in with a passkey again to continue.').waitFor();
  assert.equal(apiCalls.includes(options), false, 'the first press only warns');
  await passkey.click();
  await page.waitForFunction(() => !document.querySelector('.account-sign-in-passkey')?.disabled);
  assert.equal(apiCalls.filter((call) => call === options).length, 1, 'the second press asks once');
  // The second press left a passkey request open (no authenticator here): leave the page first.
  await closePage(page);
});

// Password, then a passkey as the second step, in Chromium with a virtual authenticator. Chrome and
// Edge allow one passkey request per page, so no background passkey request may be open here.
test('a password sign-in finishes with a passkey as the second step', LIMIT, async () => {
  guest = false;
  apiCalls.length = 0;
  secondSteps.length = 0;
  const page = await browser.newPage({ viewport: { width: 1280, height: 720 } });
  page.setDefaultTimeout(8000);
  const cdp = await page.context().newCDPSession(page);
  await cdp.send('WebAuthn.enable');
  const { authenticatorId } = await cdp.send('WebAuthn.addVirtualAuthenticator', { options: { protocol: 'ctap2', transport: 'internal', hasResidentKey: true, hasUserVerification: true, isUserVerified: true, automaticPresenceSimulation: true } });
  const { privateKey } = generateKeyPairSync('ec', { namedCurve: 'P-256' });
  await cdp.send('WebAuthn.addCredential', { authenticatorId, credential: { credentialId: CREDENTIAL.toString('base64'), isResidentCredential: false, rpId: 'localhost', privateKey: privateKey.export({ format: 'der', type: 'pkcs8' }).toString('base64'), signCount: 0 } });
  // localhost, not 127.0.0.1: a passkey needs a domain name.
  await page.goto(`http://localhost:${server.address().port}/app`);
  await page.locator('#boot-curtain').waitFor({ state: 'detached' });
  const form = page.locator('#account-panel .account-sign-in');
  const inputs = form.locator('.cfr-row:not([hidden]) input');
  await inputs.nth(0).fill('passkey-owner');
  await inputs.nth(1).fill('fixture-words');
  await form.locator('.cfr-form-bar .ac-btn-primary').click();
  await form.getByText('Your guest chats stay on this guest account').waitFor();
  await form.locator('.cfr-form-bar .ac-btn-primary').click();
  await page.getByRole('button', { name: 'Use your passkey' }).click();
  await new Promise((resolve) => { const started = Date.now(); const poll = () => (secondSteps.length || Date.now() - started > 8000 ? resolve() : setTimeout(poll, 50)); poll(); });
  assert.equal(secondSteps.length, 1, 'the passkey answered the second step');
  assert.equal(secondSteps[0].step, 'step-1');
  assert.equal(secondSteps[0].assertion?.rawId, b64url(CREDENTIAL), 'signed with the registered passkey');
  assert.equal(apiCalls.includes('POST /api/v3/auth/passkeys/login/options'), false, 'no background passkey request');
  await within(cdp.send('WebAuthn.removeVirtualAuthenticator', { authenticatorId }), 5000, 'removing the authenticator').catch(() => {});
  await within(cdp.detach(), 5000, 'detaching').catch(() => {});
  await closePage(page);
});

// An agent at its daily guest cap: the first send shows the server's busy message in the chat, makes
// no guest and does not open Create account (that is for the app's own caps).
for (const viewport of [{ name: 'phone', width: 390, height: 844 }, { name: 'desktop', width: 1280, height: 720 }]) {
  test(`a busy agent's first send says "This agent is busy, try later" at ${viewport.name} width`, LIMIT, async () => {
    guest = false;
    guestBodies.length = 0;
    const page = await browser.newPage({ viewport });
    page.setDefaultTimeout(8000);
    await page.goto(`http://127.0.0.1:${server.address().port}/app#/chat/agent-busy`);
    await page.locator('#boot-curtain').waitFor({ state: 'detached' });
    await page.evaluate(() => window.addEventListener('v3-guest-cap', () => { window.__guestCap = true; }));
    const field = page.locator('.composer-input:visible').first();
    await field.fill('Hello');
    await page.locator('.composer-btn-send:visible').first().click();
    await page.getByText('This agent is busy, try later').first().waitFor({ state: 'visible' });
    assert.deepEqual(guestBodies, [{ agent: 'agent-busy' }], 'the guest sign-in names the agent');
    assert.equal(await page.evaluate(() => window.__webagentSignedOut !== null), true, 'no guest was made');
    assert.equal(await page.evaluate(() => window.__guestCap === true), false, 'Create account is not opened');
    assert.equal(await field.inputValue(), 'Hello', 'the message stays in the composer');
    await closePage(page);
  });
}
