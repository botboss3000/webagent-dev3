// Open registration: a signed-out visitor gets the same app as a member, not the sign-in screen.
// The account section starts open with a sign-in form that signs in there (no full-page screen),
// the sidebar has no Administrator row, no guest account is made on load, and on desktop the first send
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
// While true, reads of the chat's page are refused, as while the app restarts.
let refuseChat = false;
// The guest's chats by list status, as GET /sessions answers.
let chats = { active: [], archived: [] };
const guestBodies = [];
const registerBodies = [];
// A passkey as the second step after a password (a virtual authenticator holds its key).
const CREDENTIAL = randomBytes(16);
const b64url = (bytes) => Buffer.from(bytes).toString('base64url');
const secondSteps = [];

const server = createServer(async (request, response) => {
  const url = new URL(request.url, 'http://127.0.0.1');
  const json = (status, body) => { response.writeHead(status, { 'content-type': 'application/json' }); response.end(JSON.stringify(body)); };
  if (url.pathname.startsWith('/api/')) {
    apiCalls.push(`${request.method} ${url.pathname}`);
    if (url.pathname === '/api/v3/agent-names/basil-ember') return json(200, { id: 'agent-' + '0a1b2c3d'.repeat(4) });
    if (url.pathname === '/api/v3/auth/setup-status') return json(200, { initialized: true });
    if (url.pathname === '/api/v3/auth/access-mode') return json(200, { access_mode: 'public_registered', guest_access: true, onboarding_agent: 'shared_default' });
    if (url.pathname === '/api/v3/auth/guest-login') {
      let body = '';
      for await (const chunk of request) body += chunk;
      guestBodies.push(JSON.parse(body || '{}'));
      // An agent at its own daily guest cap: the server's busy answer.
      if (guestBodies.at(-1).agent === 'agent-busy') return json(503, { error: 'This agent is busy, try later' });
      // The app's own daily guest cap.
      if (guestBodies.at(-1).agent === 'agent-capped') return json(429, { error: 'Guest chats are paused for today.' });
      guest = true;
      return json(200, { ok: true });
    }
    if (url.pathname === '/api/v3/auth/register') {
      let body = '';
      for await (const chunk of request) body += chunk;
      registerBodies.push(JSON.parse(body || '{}'));
      return json(200, { pending_approval: true });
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
    if (url.pathname === '/api/v3/sessions' && request.method === 'GET' && guest) return json(200, { sessions: chats[url.searchParams.get('status') || 'active'] });
    if (url.pathname === '/api/v3/models/agents' && guest) {
      return json(200, { agents: [{ id: 'shared_default', name: 'Main', avatar_color: '#1D4ED8' }, { id: 'agent-shared', name: 'Harbor Vet', avatar_color: '#0F766E' }] });
    }
    if (url.pathname === '/api/v3/auth/me') return guest ? json(200, { user: 'guest-1', role: 'guest', csrf_token: 't' }) : json(401, { error: 'Sign in required' });
    return json(401, { error: 'Sign in required' });
  }
  if (url.pathname === '/web/chat/chat.html' && refuseChat) { response.writeHead(503); return response.end(); }
  try {
    const rel = url.pathname === '/' || url.pathname === '/app' || url.pathname.startsWith('/agent/') ? '/web/index.html' : url.pathname;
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
// Waits until the server has seen `call` `count` times, and no more.
const waitForCalls = async (call, count) => {
  const seen = () => apiCalls.filter((entry) => entry === call).length;
  for (const end = Date.now() + 8000; seen() < count && Date.now() < end;) await new Promise((resolve) => setTimeout(resolve, 50));
  assert.equal(seen(), count, `${call} was sent ${count} times`);
};
test.after(async () => {
  await within(browser.close(), 10000, 'closing the browser').catch(() => {});
  server.closeAllConnections();
  await within(new Promise((resolve) => server.close(resolve)), 5000, 'closing the server').catch(() => {});
});

// A shared WebAgent link names its agent: the shell opens that agent's chat (the server decides access).
test('an agent\'s address /agent/<name> opens that agent\'s chat', LIMIT, async () => {
  guest = false;
  const page = await browser.newPage({ viewport: { width: 390, height: 844 } });
  page.setDefaultTimeout(8000);
  await page.goto(`http://127.0.0.1:${server.address().port}/agent/agent-shared`);
  await page.locator('#boot-curtain').waitFor({ state: 'detached' });
  assert.equal(await page.evaluate(() => window.__webagentChatAgent), 'agent-shared');
  const drawerOpen = () => page.evaluate(() => document.body.classList.contains('menu-open'));
  assert.equal(await drawerOpen(), false, 'a shared chat link keeps the phone drawer closed');
  // A link to one conversation keeps it closed too; being signed out for a reason opens it anywhere.
  await page.goto(`http://127.0.0.1:${server.address().port}/app?session_id=chat-1`);
  await page.locator('#boot-curtain').waitFor({ state: 'detached' });
  assert.equal(await drawerOpen(), false, 'a conversation link keeps the phone drawer closed');
  // So does the landing page's link to Plans.
  await page.goto('about:blank');
  await page.goto(`http://127.0.0.1:${server.address().port}/app#/plans`);
  await page.locator('#boot-curtain').waitFor({ state: 'detached' });
  assert.equal(await drawerOpen(), false, 'the link to Plans keeps the phone drawer closed');
  // Another page opens it, also when its address keeps a conversation beside it.
  await page.goto('about:blank');
  await page.goto(`http://127.0.0.1:${server.address().port}/app?session_id=chat-1#/sessions`);
  await page.locator('#boot-curtain').waitFor({ state: 'detached' });
  assert.equal(await drawerOpen(), true, 'a page with a conversation in its address opens the phone drawer');
  await page.goto('about:blank');
  await page.goto(`http://127.0.0.1:${server.address().port}/app?session_id=chat-1`);
  await page.locator('#boot-curtain').waitFor({ state: 'detached' });
  await page.evaluate(() => sessionStorage.setItem('v3-signed-out-message', 'Signed out after too many wrong tries'));
  await page.reload();
  await page.locator('#boot-curtain').waitFor({ state: 'detached' });
  assert.equal(await drawerOpen(), true, 'the reason for a sign-out opens the drawer');
  await page.getByText('Signed out after too many wrong tries').waitFor();
  await closePage(page);
});

// A link with a short name is looked up once; an id is used as it is, and an unknown name too.
test('a shared link with a short name opens the agent it names', LIMIT, async () => {
  guest = false;
  const id = 'agent-' + '0a1b2c3d'.repeat(4);
  for (const [name, expected, lookups] of [['basil-ember', id, 1], [id, id, 0], ['shared_default', 'shared_default', 0], ['nobody-here', 'nobody-here', 1]]) {
    apiCalls.length = 0;
    const page = await browser.newPage({ viewport: { width: 390, height: 844 } });
    page.setDefaultTimeout(8000);
    await page.goto(`http://127.0.0.1:${server.address().port}/agent/${name}`);
    await page.locator('#boot-curtain').waitFor({ state: 'detached' });
    assert.equal(await page.evaluate(() => window.__webagentChatAgent), expected);
    assert.equal(apiCalls.filter((call) => call.includes('/agent-names/')).length, lookups, name);
    await closePage(page);
  }
});

// Somebody signed in gets the linked agent's newest chat, or an empty one; never another agent's.
test('a shared link opens a chat of its own agent for somebody who has others', LIMIT, async () => {
  guest = true;
  chats = { active: [{ id: 'chat-new', agent_id: 'agent-other', last_active_at: 9 }, { id: 'chat-old', agent_id: 'agent-shared', last_active_at: 5 }], archived: [] };
  for (const width of [390, 1280]) {
    for (const [agent, session] of [['agent-shared', 'chat-old'], ['agent-unused', null]]) {
      const page = await browser.newPage({ viewport: { width, height: 844 } });
      page.setDefaultTimeout(8000);
      await page.goto(`http://127.0.0.1:${server.address().port}/agent/${agent}`);
      const host = page.locator(`[data-chat-agent="${agent}"]`).first();
      await host.waitFor({ state: 'attached' });
      await page.waitForLoadState('networkidle');
      assert.equal(new URL(page.url()).pathname, `/agent/${agent}` + (session ? `/chat/${session}` : ''), `${agent} at ${width}`);
      assert.equal(await page.locator('[data-chat-agent="agent-other"]').count(), 0, `${agent} at ${width}`);
      // The chat column shows the linked agent's picture, never the main agent's.
      const letters = await page.locator('[data-chat-agent] :is(.agent-placeholder-avatar, .chat-agent-avatar)').allTextContents();
      assert.deepEqual([...new Set(letters)], agent === 'agent-shared' ? ['H'] : [], `${agent} at ${width}`);
      await closePage(page);
    }
  }
  guest = false;
  chats = { active: [], archived: [] };
});

for (const viewport of [{ name: 'phone', width: 390, height: 844 }, { name: 'desktop', width: 1280, height: 720 }]) {
  test(`open mode, signed out at ${viewport.name} width: member app, sign-in form in the account section, guest made on first send`, LIMIT, async () => {
    guest = false;
    chats = { active: [], archived: [] };
    apiCalls.length = 0;
    const page = await browser.newPage({ viewport });
    page.setDefaultTimeout(8000);
    await page.goto(`http://127.0.0.1:${server.address().port}/app`);
    await page.locator('#boot-curtain').waitFor({ state: 'detached' });
    assert.equal(await page.locator('#app-restricted-overlay').count(), 0, 'no sign-in screen');
    assert.notEqual(new URL(page.url()).hash, '#/chat', 'the visitor starts on the member start page');
    assert.equal(await page.locator('#sidebar-nav').getByText('All Sessions').count(), 1, 'All sessions shows with no sessions');
    assert.equal(await page.locator('#sidebar-nav').getByText('Administrator', { exact: true }).count(), 0, 'no Administrator row for visitors');
    assert.equal(await page.locator('#account-panel').isVisible(), true, 'the account section starts open');
    // At phone width the sidebar is a drawer, which starts open so the sign-in form is in view.
    assert.equal(await page.evaluate(() => document.body.classList.contains('menu-open')), viewport.name === 'phone', 'the phone drawer starts open');
    // The sign-in form is the shared config form: stacked rows directly on the account panel, no list frame, no row hover and no unsaved-changes note.
    const form = page.locator('#account-panel .account-sign-in');
    assert.equal(await form.locator('.cfr-stage').count(), 1, 'the rows sit directly on the sign-in stage');
    assert.equal(await form.locator('.account-panel-label').count(), 0, 'no Sign in heading above the fields');
    const buttons = await form.evaluate((el) => {
      const box = el.getBoundingClientRect();
      return [...el.querySelectorAll('.cfr-form-bar .btn-primary, .account-sign-in-toggle')].map((button) => {
        const rect = button.getBoundingClientRect();
        return {
          text: button.textContent,
          inside: rect.left >= box.left - 0.5 && rect.right <= box.right + 0.5,
          padding: getComputedStyle(button).paddingLeft,
        };
      });
    });
    assert.deepEqual(buttons.map((button) => button.text), ['Create account', 'Sign in'], 'the two buttons sit below the fields');
    const oneRow = () => form.locator('.cfr-form-bar button').evaluateAll((all) => { const [a, b] = all.map((node) => node.getBoundingClientRect()); return Math.abs(a.top - b.top) < 1 && Math.abs(a.height - b.height) < 1 && a.right < b.left; });
    assert.equal(await oneRow(), true, 'Create account and Sign in share one row');
    // Both buttons sit together at the right end of the fields.
    const rightAligned = () => form.evaluate((el) => {
      const [a, b] = [...el.querySelectorAll('.cfr-form-bar button')].map((node) => node.getBoundingClientRect());
      const field = el.querySelector('.cfr-row:not([hidden]) input').getBoundingClientRect();
      return Math.abs(b.right - field.right) < 1 && b.left - a.right <= 8.5;
    });
    assert.equal(await rightAligned(), true, 'Create account and Sign in are right aligned');
    assert.equal(await form.getByRole('textbox', { name: 'Username', exact: true }).count(), 1, 'the name field is labelled Username');
    assert.equal(buttons.every((button) => button.inside), true, 'both buttons fit the sidebar width');
    assert.deepEqual(buttons.map((button) => button.padding), ['8px', '8px'], 'the buttons use the reduced inner padding');
    assert.equal(await form.locator('.list').count(), 0, 'the sign-in form has no bordered list');
    // Passkey sign-in is not validated yet, so nobody is offered it (docs/roadmap/passkey-sign-in.md).
    assert.equal(await form.locator('.account-sign-in-passkey').isVisible(), false, 'the passkey button is hidden');
    // Opening the page asks the server for no passkey challenge.
    assert.equal(apiCalls.includes('POST /api/v3/auth/passkeys/login/options'), false, 'no passkey request on page open');
    assert.equal(await form.locator('.cfr-row.cfr-stacked').count(), 3, 'three stacked rows');
    assert.equal(await form.locator('.cfr-row.cfr-no-hover').count(), 3, 'row hover is off');
    const inputs = form.locator('.cfr-row:not([hidden]) input');
    await inputs.nth(0).fill('someone');
    await inputs.nth(1).fill('wrong-password');
    assert.equal(await inputs.nth(1).getAttribute('type'), 'password');
    assert.equal(await form.locator('.cfr-form-state').textContent(), '', 'no unsaved-changes note');
    assert.equal(await form.locator('.cfr-form-bar .btn-primary').isDisabled(), false, 'Sign in is ready after typing');
    assert.equal(apiCalls.includes('POST /api/v3/auth/login'), false, 'typing sends nothing');
    // No guest account, so no warning: the first click signs in.
    await form.locator('.cfr-form-bar .btn-primary').click();
    await form.getByText('Incorrect username or password').waitFor();
    assert.equal(apiCalls.filter((call) => call === 'POST /api/v3/auth/login').length, 1, 'the first click signs in');
    assert.equal(await page.getByText('Your guest chats stay').count(), 0, 'no warning without guest chats');
    // A guest without a chat is not asked either.
    guest = true;
    await form.locator('.cfr-form-bar .btn-primary').click();
    await waitForCalls('POST /api/v3/auth/login', 2);
    assert.equal(await page.getByText('Your guest chats stay').count(), 0, 'no warning for a guest with no chats');
    // With a guest chat (here an archived one) a dialog asks first; Cancel and Escape send nothing.
    chats = { active: [], archived: [{ id: 'chat-1' }] };
    const dialog = page.getByRole('dialog', { name: 'Leave your guest chats?' });
    for (const leave of [() => dialog.getByRole('button', { name: 'Cancel' }).click(), () => page.keyboard.press('Escape')]) {
      await form.locator('.cfr-form-bar .btn-primary').click();
      await dialog.waitFor();
      const box = await dialog.boundingBox();
      assert.equal(box.x >= 0 && box.x + box.width <= viewport.width, true, 'the dialog fits the screen');
      assert.equal(await form.getByText('Your guest chats stay').count(), 0, 'the form itself shows no warning');
      await leave();
      await dialog.waitFor({ state: 'detached' });
    }
    assert.equal(apiCalls.filter((call) => call === 'POST /api/v3/auth/login').length, 2, 'cancelling sends nothing');
    assert.equal(await inputs.nth(0).inputValue(), 'someone', 'cancelling keeps what was typed');
    await form.locator('.cfr-form-bar .btn-primary').click();
    await dialog.getByRole('button', { name: 'Sign in' }).click();
    await waitForCalls('POST /api/v3/auth/login', 3);
    // Approved once: another try is not asked again.
    await form.locator('.cfr-form-bar .btn-primary').click();
    await waitForCalls('POST /api/v3/auth/login', 4);
    assert.equal(await dialog.count(), 0, 'asked once per page');
    guest = false;
    chats = { active: [], archived: [] };
    // Create account shares the same plain form and rows.
    await form.locator('.account-sign-in-toggle').click();
    assert.equal(await form.locator('.cfr-stage').getAttribute('aria-label'), 'Create account');
    assert.equal(await oneRow(), true, 'Log in and Create account share one row');
    assert.equal(await rightAligned(), true, 'Log in and Create account are right aligned');
    assert.deepEqual(await form.locator('.cfr-form-bar button').allTextContents(), ['Log in', 'Create account']);
    assert.equal(await form.locator('.account-panel-label').count(), 0, 'no Create account heading above the fields');
    assert.equal(await form.locator('.cfr-stage').count(), 1, 'Create account keeps the plain stage');
    assert.equal(await form.locator('.list').count(), 0, 'Create account has no bordered list');
    assert.equal(await form.locator('.cfr-row.cfr-no-hover').count(), 3, 'Create account rows have no hover');
    assert.equal(await form.locator('.cfr-row:not([hidden])').count(), 3, 'Create account shows the repeat-password row');
    assert.equal(await form.getByText('Display name').count(), 0, 'no display name is asked for');
    // Two different passwords send nothing; matching ones create the account.
    registerBodies.length = 0;
    const typed = ['fixture', 'words'].join('-');
    const repeat = form.getByLabel('Repeat password', { exact: true });
    assert.equal(await repeat.getAttribute('type'), 'password');
    await inputs.nth(0).fill('new-person');
    const inputPassword = inputs.nth(1);
    await inputPassword.fill(typed);
    // The difference shows while typing, before any press, and clears once they match.
    const differ = form.getByText('The two passwords do not match.');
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
    await form.locator('.cfr-form-bar .btn-primary').click();
    await form.getByText('The two passwords do not match.').waitFor();
    assert.equal(registerBodies.length, 0, 'different passwords send nothing');
    await repeat.fill(typed);
    await form.locator('.cfr-form-bar .btn-primary').click();
    await form.getByText('Account created and waiting for administrator approval.').waitFor();
    assert.deepEqual(registerBodies, [{ username: 'new-person', password: typed }], 'only the login and one password are sent');
    assert.deepEqual([await inputs.nth(1).inputValue(), await repeat.inputValue()], ['', ''], 'both passwords are cleared');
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

// The passkey button signs in too, so with guest chats it opens the same dialog and sends nothing
// until that is approved.
test('the sidebar passkey button asks about guest chats first and requests nothing on page open', { ...LIMIT, skip: 'hidden until validated: docs/roadmap/passkey-sign-in.md' }, async () => {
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
  guest = true;
  chats = { active: [{ id: 'chat-1' }], archived: [] };
  await passkey.click();
  const dialog = page.getByRole('dialog', { name: 'Leave your guest chats?' });
  await dialog.waitFor();
  assert.equal(apiCalls.includes(options), false, 'nothing is requested before the answer');
  await dialog.getByRole('button', { name: 'Sign in' }).click();
  await waitForCalls(options, 1);
  guest = false;
  chats = { active: [], archived: [] };
  // The approved press left a passkey request open (no authenticator here): leave the page first.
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
  await form.locator('.cfr-form-bar .btn-primary').click();
  // Back from the second step: the form never says Saved, and Sign in can be pressed again.
  await page.getByRole('button', { name: 'Back' }).click();
  await form.getByText('Sign-in was not finished. Please try again.').waitFor();
  assert.equal(await form.getByText(/Saved|Saving/).count(), 0, 'no saved text on a sign-in');
  await form.locator('.cfr-form-bar .btn-primary').click();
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
    await page.goto(`http://127.0.0.1:${server.address().port}/agent/agent-busy`);
    await page.locator('#boot-curtain').waitFor({ state: 'detached' });
    const field = page.locator('.composer-input:visible').first();
    await field.fill('Hello');
    await page.locator('.composer-btn-send:visible').first().click();
    await page.getByText('This agent is busy, try later').first().waitFor({ state: 'visible' });
    assert.deepEqual(guestBodies, [{ agent: 'agent-busy' }], 'the guest sign-in names the agent');
    assert.equal(await page.evaluate(() => window.__webagentSignedOut !== null), true, 'no guest was made');
    assert.equal(await page.locator('[data-sign-in-card]').count(), 0, 'Create account is not opened');
    assert.equal(await field.inputValue(), 'Hello', 'the message stays in the composer');
    await closePage(page);
  });
}

// /login and /signup open the sidebar's form in the panel above the message box; nothing typed with
// them is sent or kept, and at the app's own guest cap the chat opens Create account itself.
for (const viewport of [{ name: 'phone', width: 390, height: 844 }, { name: 'desktop', width: 1280, height: 720 }]) {
  test(`/login and /signup open the sign-in form in the chat at ${viewport.name} width`, LIMIT, async () => {
    guest = false;
    apiCalls.length = 0;
    guestBodies.length = 0;
    registerBodies.length = 0;
    const page = await browser.newPage({ viewport });
    page.setDefaultTimeout(8000);
    await page.goto(`http://127.0.0.1:${server.address().port}/agent/agent-shared`);
    await page.locator('#boot-curtain').waitFor({ state: 'detached' });
    const field = page.locator('.composer-input:visible').first();
    const say = async (text) => { await field.fill(text); await page.locator('.composer-btn-send:visible').first().click(); };
    const card = page.locator('#chat-action-panel [data-sign-in-card]');
    const typed = ['fixture', 'words'].join('-');
    await say(`/login someone ${typed}`);
    await card.waitFor();
    // A phone hides the message box while a field in the panel is typed in, so it is read where it is.
    const draft = () => page.evaluate(() => [...document.querySelectorAll('.composer-input')].map((node) => node.value).join(''));
    assert.equal(await draft(), '', 'the command leaves the message box');
    assert.equal(await page.evaluate((word) => JSON.stringify([{ ...localStorage }, { ...sessionStorage }]).includes(word), typed), false, 'nothing typed after it is kept');
    assert.match(await card.locator('.chat-action-heading').innerText(), /^Sign in to chat with /);
    assert.equal(await card.locator('.cfr-row:not([hidden]) input').count(), 2, 'username and password');
    const box = await card.boundingBox();
    const surface = page.locator('.composer-surface:visible');
    const bar = await surface.count() ? await surface.first().boundingBox() : null;
    assert.ok(box.x >= 0 && box.x + box.width <= viewport.width && box.y >= 0 && box.y + box.height <= viewport.height, `the card is on screen: ${JSON.stringify(box)}`);
    assert.ok(!bar || box.y + box.height <= bar.y + 1, `the card sits above the message box: ${JSON.stringify({ box, bar })}`);
    if (process.env.SHOT) await page.screenshot({ path: `${process.env.SHOT}/chat-login-${viewport.name}.png` });
    // A wrong password is said in the card, which stays.
    const inputs = card.locator('.cfr-row:not([hidden]) input');
    await inputs.nth(0).fill('someone');
    await inputs.nth(1).fill(typed);
    await inputs.nth(1).press('Enter');
    await card.getByText('Incorrect username or password').waitFor();
    // Forgot password? asks for the address there.
    await card.getByRole('button', { name: 'Forgot password?' }).click();
    assert.equal(await card.getByLabel('Email address of your account').isVisible(), true);
    await card.getByRole('button', { name: 'Create account' }).click();
    assert.match(await card.locator('.chat-action-heading').innerText(), /^Create an account to chat with /);
    assert.equal(await card.getByRole('button', { name: 'Forgot password?' }).isVisible(), false);
    await card.getByRole('button', { name: 'Dismiss' }).click();
    assert.equal(await card.count(), 0);
    // /signup opens on Create account; a second command replaces the card.
    await say('/SignUp');
    await card.waitFor();
    assert.equal(await inputs.count(), 3, 'username and the password twice');
    if (process.env.SHOT) await page.screenshot({ path: `${process.env.SHOT}/chat-signup-${viewport.name}.png` });
    await inputs.nth(0).fill('new-person');
    await inputs.nth(1).fill(typed);
    await inputs.nth(2).fill(typed);
    await card.locator('.cfr-form-bar .btn-primary').click();
    await card.getByText('Account created and waiting for administrator approval.').waitFor();
    assert.deepEqual(registerBodies, [{ username: 'new-person', password: typed, agent: 'agent-shared' }]);
    await card.getByRole('button', { name: 'Dismiss' }).click();
    assert.deepEqual(guestBodies, [], 'no guest account is made for a command');
    assert.equal(apiCalls.some((call) => call.startsWith('POST /api/v3/sessions')), false, 'no chat is started for a command');
    await closePage(page);
  });

  test(`at the app's daily guest cap the chat offers Create account at ${viewport.name} width`, LIMIT, async () => {
    guest = false;
    const page = await browser.newPage({ viewport });
    page.setDefaultTimeout(8000);
    await page.goto(`http://127.0.0.1:${server.address().port}/agent/agent-capped`);
    await page.locator('#boot-curtain').waitFor({ state: 'detached' });
    const field = page.locator('.composer-input:visible').first();
    await field.fill('Hello');
    await page.locator('.composer-btn-send:visible').first().click();
    const card = page.locator('#chat-action-panel [data-sign-in-card]');
    await card.getByText('Create an account to chat now.').waitFor();
    assert.equal(await card.locator('.cfr-row:not([hidden]) input').count(), 3);
    await page.getByText('Guest chats are paused for today.').first().waitFor();
    await card.getByRole('button', { name: 'Dismiss' }).click();
    assert.equal(await field.inputValue(), 'Hello', 'the message stays in the composer');
    await closePage(page);
  });
}

test('/login says who is signed in, and a guest who signs in comes back without the guest chat', LIMIT, async () => {
  const page = await browser.newPage({ viewport: { width: 390, height: 844 } });
  page.setDefaultTimeout(8000);
  let me = { user: 'someone', display_name: 'Some One', role: 'user', csrf_token: 't' };
  let signedIn = 0;
  await page.route('**/api/v3/auth/me*', (route) => route.fulfill({ json: me }));
  await page.route('**/api/v3/auth/login', (route) => { signedIn += 1; return route.fulfill({ json: { ok: true } }); });
  guest = true;
  chats = { active: [], archived: [] };
  const open = async () => {
    await page.goto('about:blank');
    await page.goto(`http://127.0.0.1:${server.address().port}/agent/agent-shared`);
    await page.locator('#boot-curtain').waitFor({ state: 'detached' });
    await page.locator('.composer-input:visible').first().fill('/login');
    await page.locator('.composer-btn-send:visible').first().click();
  };
  const card = page.locator('#chat-action-panel [data-sign-in-card]');
  await open();
  await card.getByText('Signed in as Some One').waitFor();
  assert.equal(await card.locator('input').count(), 0);
  assert.deepEqual(await card.getByRole('button').allTextContents(), ['Dismiss', 'Sign out']);
  me = { user: 'guest-1', role: 'guest', csrf_token: 't' };
  await open();
  await card.locator('input').first().waitFor();
  await page.evaluate(() => { const url = new URL(location.href); url.searchParams.set('session_id', 'guest-chat'); history.replaceState(history.state, '', url); });
  await card.locator('input').nth(0).fill('someone');
  await card.locator('input').nth(1).fill(['fixture', 'words'].join('-'));
  await Promise.all([page.waitForEvent('load'), card.locator('.cfr-form-bar .btn-primary').click()]);
  assert.equal(signedIn, 1);
  assert.equal(new URL(page.url()).searchParams.has('session_id'), false, 'the guest chat is not opened for the account');
  assert.equal(new URL(page.url()).pathname, '/agent/agent-shared');
  guest = false;
  await closePage(page);
});

// An agent with accounts of its own: whoever is signed in with others is told what going on ends.
for (const viewport of [{ name: 'phone', width: 390, height: 844 }, { name: 'desktop', width: 1280, height: 720 }]) {
  test(`an agent with its own accounts asks before another sign-in ends at ${viewport.name} width`, LIMIT, async () => {
    const page = await browser.newPage({ viewport });
    page.setDefaultTimeout(8000);
    let me = { user: 'someone', display_name: 'Some One', role: 'user', csrf_token: 't' };
    const logins = [];
    const asked = [];
    await page.route('**/api/v3/auth/me*', (route) => {
      const agent = new URL(route.request().url()).searchParams.get('agent');
      if (agent) asked.push(agent);
      return route.fulfill({ json: agent ? { ...me, other_accounts: true } : me });
    });
    await page.route('**/api/v3/auth/login', (route) => { logins.push(route.request().postDataJSON()); return route.fulfill({ json: { ok: true } }); });
    guest = true;
    guestBodies.length = 0;
    apiCalls.length = 0;
    chats = { active: [], archived: [] };
    const open = async () => {
      await page.goto('about:blank');
      await page.goto(`http://127.0.0.1:${server.address().port}/agent/agent-shared`);
      await page.locator('#boot-curtain').waitFor({ state: 'detached' });
    };
    const field = page.locator('.composer-input:visible').first();
    const send = async () => { await field.fill('Hello'); await page.locator('.composer-btn-send:visible').first().click(); };
    const card = page.locator('#chat-action-panel [data-sign-in-card]');
    const dialog = page.locator('dialog.confirm-dialog');
    await open();
    await send();
    await card.getByText('This agent has its own accounts.').waitFor();
    assert.ok(asked.includes('agent-shared'));
    assert.deepEqual(guestBodies, [], 'an account never turns into a guest by itself');
    await card.locator('input').nth(0).fill('at-the-shop');
    await card.locator('input').nth(1).fill(['fixture', 'words'].join('-'));
    const submit = card.locator('.cfr-form-bar .btn-primary');
    await submit.click();
    await dialog.getByText(/^This signs you out of .+ as Some One\.$/).waitFor();
    if (process.env.SHOT) await page.screenshot({ path: `${process.env.SHOT}/own-accounts-${viewport.name}.png` });
    await dialog.getByRole('button', { name: 'Cancel' }).click();
    assert.deepEqual(logins, [], 'nothing is sent before the answer');
    await submit.click();
    await Promise.all([page.waitForEvent('load'), dialog.getByRole('button', { name: 'Sign in' }).click()]);
    assert.equal(logins.length, 1);
    assert.equal(logins[0].agent, 'agent-shared');

    // A guest with chats is asked before the first message, and goes on as a guest of the agent.
    me = { user: 'guest-1', role: 'guest', csrf_token: 't' };
    chats = { active: [{ id: 'kept' }], archived: [] };
    await open();
    await send();
    await dialog.getByText('Leave your guest chats?').waitFor();
    if (process.env.SHOT) await page.screenshot({ path: `${process.env.SHOT}/own-accounts-guest-${viewport.name}.png` });
    await dialog.getByRole('button', { name: 'Cancel' }).click();
    await page.getByText('Not sent: your guest chats are kept.').first().waitFor();
    assert.deepEqual(guestBodies, []);
    assert.equal(await field.inputValue(), 'Hello', 'the message stays in the composer');
    await page.locator('.composer-btn-send:visible').first().click();
    await dialog.getByRole('button', { name: 'Continue' }).click();
    await waitForCalls('POST /api/v3/auth/guest-login', 1);
    assert.deepEqual(guestBodies, [{ agent: 'agent-shared', leave: true }]);
    guest = false;
    await closePage(page);
  });
}

test('a mailed link keeps the name of its accounts, and anything else is refused unsent', LIMIT, async () => {
  guest = false;
  const page = await browser.newPage({ viewport: { width: 390, height: 844 } });
  page.setDefaultTimeout(8000);
  const sent = [];
  await page.route('**/api/v3/auth/email/verify', (route) => { sent.push(route.request().postDataJSON().token); return route.fulfill({ json: { message: 'Confirmed here.' } }); });
  const open = async (token) => {
    await page.goto('about:blank');
    await page.goto(`http://127.0.0.1:${server.address().port}/app#verify=${token}`);
  };
  for (const name of ['app_accounts', 'acc_' + '0a'.repeat(16)]) {
    await open(`${name}.${'ab'.repeat(32)}`);
    await page.getByText('Confirmed here.').waitFor();
    assert.equal(sent.at(-1), `${name}.${'ab'.repeat(32)}`);
  }
  await open('ab'.repeat(32));
  await page.getByText('This link is no longer valid. Ask for a new one.').waitFor();
  assert.equal(sent.length, 2);
  await closePage(page);
});

test("the website widget's sign-up popup opens the sidebar form on Create account", LIMIT, async () => {
  guest = false;
  const page = await browser.newPage({ viewport: { width: 480, height: 700 } });
  page.setDefaultTimeout(8000);
  await page.goto(`http://127.0.0.1:${server.address().port}/app?embed_auth=signup`);
  await page.locator('#boot-curtain').waitFor({ state: 'detached' });
  const form = page.locator('.account-sign-in');
  await form.getByRole('button', { name: 'Create account', exact: true }).waitFor();
  assert.equal(await form.locator('.cfr-row:not([hidden]) input').count(), 3, 'username and the password twice');
  await closePage(page);
});

test('the chat on a phone names its agent to a signed-out visitor', LIMIT, async () => {
  guest = false;
  const page = await browser.newPage({ viewport: { width: 390, height: 844 } });
  page.setDefaultTimeout(8000);
  await page.goto(`http://127.0.0.1:${server.address().port}/app#/chat/shared_default`);
  await page.locator('#boot-curtain').waitFor({ state: 'detached' });
  const meta = await page.waitForFunction(() => document.querySelector('.chat-page')?.chatAgentMeta);
  const { brand } = await import('../shared-assets/brand/brand.js');
  assert.equal((await meta.jsonValue()).name, brand.name);
  await closePage(page);
});

test('a chat that could not load says so and loads on Try again', LIMIT, async () => {
  guest = true;
  // A phone may hold the chat column too, hidden: only the chat page's own box counts there.
  for (const [width, at, place] of [[390, '#/chat', '.chat-page '], [1280, '', '']]) {
    refuseChat = true;
    const page = await browser.newPage({ viewport: { width, height: 844 } });
    page.setDefaultTimeout(8000);
    const errors = [];
    page.on('pageerror', (error) => errors.push(error.message));
    await page.goto(`http://127.0.0.1:${server.address().port}/app${at}`);
    const box = page.locator(`${place}.chat-unavailable`);
    await box.getByText('The chat could not load.').waitFor();
    await page.locator('#boot-curtain').waitFor({ state: 'detached' });
    refuseChat = false;
    await box.getByRole('button', { name: 'Try again' }).click();
    await page.locator(`${place}#composer`).first().waitFor();
    assert.equal(await box.count(), 0);
    assert.deepEqual(errors, [], `no uncaught error at ${width}`);
    await closePage(page);
  }
  guest = false;
});
