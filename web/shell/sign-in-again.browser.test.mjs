// The box over the app for somebody whose account sign-in ended by itself (shell/sign-in-again.js): in an open page, after a
// reload, in two tabs, and never for a restart, a refusal meant for something else, an own Sign Out or a guest.

import test from 'node:test';
import assert from 'node:assert/strict';
import { createServer } from 'node:http';
import { readFile } from 'node:fs/promises';
import { fileURLToPath } from 'node:url';
import path from 'node:path';

const WEB = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
const { chromium } = await import(process.env.PLAYWRIGHT_MODULE || 'playwright');
const TYPES = { '.html': 'text/html', '.css': 'text/css', '.js': 'text/javascript', '.mjs': 'text/javascript', '.json': 'application/json', '.svg': 'image/svg+xml', '.woff2': 'font/woff2' };
const PEOPLE = { ana: { user_id: 'u-ana', user: 'ana', role: 'user', csrf_token: 'ana-1' }, ben: { user_id: 'u-ben', user: 'ben', role: 'user', csrf_token: 'ben-1' }, guest: { user_id: 'u-guest', user: 'guest', role: 'guest', csrf_token: 'guest-1' } };
// Who is signed in, whether visitors may use the app, and what every request answers meanwhile.
let person = null;
let open = true;
let broken = 0;
let asked = 0;
// Who each accepted write was saved as.
let written = [];
let passwords = [];

const server = createServer(async (request, response) => {
  const url = new URL(request.url, 'http://127.0.0.1');
  const json = (status, body) => { response.writeHead(status, { 'content-type': 'application/json' }); response.end(JSON.stringify(body)); };
  if (url.pathname.startsWith('/api/')) {
    const at = url.pathname.slice('/api/v3'.length);
    if (at === '/auth/me') asked += 1;
    if (broken) return json(broken, { error: 'Not now' });
    if (at === '/probe') return json(401, { error: 'Incorrect password' });
    if (at === '/auth/setup-status') return json(200, { initialized: true });
    if (at === '/auth/access-mode') return json(200, open ? { access_mode: 'public_registered', guest_access: true, onboarding_agent: 'shared_default' } : { access_mode: 'admin_approval', guest_access: false });
    if (at === '/auth/login') {
      let body = '';
      for await (const chunk of request) body += chunk;
      // An agent that was deleted refuses every sign-in of its accounts.
      if (JSON.parse(body).agent) return json(401, { error: 'Sign in required' });
      if (JSON.parse(body).username === 'codes') return json(200, { second_factor: true, step: 'step-1', methods: ['totp'] });
      person = PEOPLE[JSON.parse(body).username] || null;
      return person ? json(200, { ok: true }) : json(401, { error: 'Sign in required' });
    }
    if (at === '/auth/login/second-factor') { person = PEOPLE.ana; return json(200, { ok: true }); }
    if (at === '/auth/password-reset/confirm' || at === '/auth/email/verify') {
      let body = '';
      for await (const chunk of request) body += chunk;
      if (JSON.parse(body).new_password) passwords.push(JSON.parse(body).new_password);
      return json(200, { username: 'ana', message: at === '/auth/email/verify' ? 'Your email address is confirmed.' : '' });
    }
    if (!person) return json(401, { error: 'Sign in required' });
    if (at === '/auth/logout') { person = null; return json(200, { ok: true }); }
    if (at === '/auth/me') return json(200, person);
    if (at === '/note') {
      if (request.headers['x-csrf-token'] !== person.csrf_token) return json(403, { error: 'Invalid request token' });
      written.push(person.user);
      return json(200, { ok: true });
    }
    if (at === '/models/agents') return json(200, { agents: [{ id: 'shared_default', name: 'Main' }] });
    if (at === '/sessions') return json(200, { sessions: [] });
    return json(404, { error: 'Not here' });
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
const APP = `http://127.0.0.1:${server.address().port}/app`;
const browser = await chromium.launch({ headless: true, executablePath: process.env.CHROMIUM_PATH, args: ['--no-sandbox'] });
test.after(async () => { await browser.close(); server.closeAllConnections(); await new Promise((resolve) => server.close(resolve)); });
const LIMIT = { timeout: 45000 };
const DESKTOP = { width: 1280, height: 720 };
const PHONE = { width: 390, height: 844 };

// A browser of its own, with `who` signed in and the app open.
async function start(who, { viewport = DESKTOP, openMode = true } = {}) {
  person = who ? PEOPLE[who] : null;
  open = openMode;
  broken = 0;
  written = [];
  passwords = [];
  const context = await browser.newContext({ viewport, reducedMotion: 'reduce', hasTouch: viewport === PHONE });
  context.setDefaultTimeout(20000);
  return { context, page: await tab(context) };
}
async function tab(context) {
  const page = await context.newPage();
  await page.goto(APP);
  await ready(page);
  return page;
}
const ready = (page) => page.locator('#boot-curtain').waitFor({ state: 'detached' });
const notice = (page) => page.locator('dialog#app-restricted-overlay');
// Any request of a page: several at once, as the parts of the app make them.
const use = (page, at = '/notifications/counts', times = 3) => page.evaluate(([path, count]) => Promise.all(Array.from({ length: count }, () => fetch('/api/v3' + path))).then(() => {}), [at, times]);
const signIn = async (page, name) => {
  await notice(page).getByLabel('Username', { exact: true }).fill(name);
  await notice(page).getByLabel('Password', { exact: true }).fill(['fixture', 'words'].join('-'));
  await notice(page).locator('#login-submit').click();
};
const settle = (page) => page.waitForTimeout(700);

for (const [name, viewport] of [['phone', PHONE], ['desktop', DESKTOP]]) {
  test(`forced out in an open page at ${name} width: the sign-in box covers the app, can't be closed, and keeps what was typed`, LIMIT, async () => {
    const { context, page } = await start('ana', { viewport });
    assert.equal(await notice(page).count(), 0, 'nothing while signed in');
    // Something being typed on the page.
    await page.evaluate(() => { const field = Object.assign(document.createElement('textarea'), { id: 'typed' }); document.getElementById('page-body').prepend(field); window.samePage = true; });
    await page.locator('#typed').fill('half a sentence', { force: true });
    person = null;
    await use(page, '/notifications/counts', 8);
    await notice(page).waitFor();
    await settle(page);
    assert.equal(await notice(page).count(), 1, 'one notice, however many requests failed');
    assert.equal(await page.getByRole('dialog', { name: 'You were signed out' }).count(), 1);
    assert.deepEqual(await notice(page).locator('button:visible').allTextContents(), ['Forgot password?', 'Sign in', 'Create an account'], 'no way to close it or go round it');
    assert.equal(await page.evaluate(() => document.activeElement.id), 'login-username', 'ready to type');
    if (process.env.OUT) await page.screenshot({ path: `${process.env.OUT}/box-${name}.png` });
    // The middle of the screen, every corner over the app, and no scrolling sideways.
    assert.deepEqual(await page.evaluate(() => {
      const box = document.querySelector('.private-access-card').getBoundingClientRect();
      const over = [[2, 2], [innerWidth - 2, 2], [2, innerHeight - 2], [innerWidth - 2, innerHeight - 2]].every(([x, y]) => document.elementFromPoint(x, y).closest('#app-restricted-overlay'));
      return { over, across: Math.abs(box.left + box.right - innerWidth) < 3, down: Math.abs(box.top + box.bottom - innerHeight) < 3, fits: box.top >= 0 && box.left >= 0 };
    }), { over: true, across: true, down: true, fits: true });
    for (let press = 0; press < 3; press += 1) await page.keyboard.press('Escape');
    await page.mouse.click(4, 4);
    await settle(page);
    assert.equal(await notice(page).isVisible(), true, 'Esc and a press beside it leave it');
    // A wrong password leaves it; the same person signing in takes it away and keeps the page.
    await signIn(page, 'nobody');
    await notice(page).getByText('Incorrect username or password').waitFor();
    PEOPLE.ana.csrf_token = 'ana-2';
    await signIn(page, 'ana');
    await notice(page).waitFor({ state: 'detached' });
    assert.deepEqual(await page.evaluate(() => [window.samePage, document.getElementById('typed').value]), [true, 'half a sentence']);
    assert.equal(await page.evaluate(async () => (await import('/web/shell/api.js')).csrf()), 'ana-2', 'the next save carries the new token');
    await page.locator('#typed').fill('and the rest', { force: true });
    await context.close();
  });
}

test('after a reload the visitor page shows it until an account signs in; a guest made meanwhile changes nothing', LIMIT, async () => {
  const { context, page } = await start('ana');
  assert.match(await page.evaluate(() => localStorage.getItem('app.account-sign-in')), /^\d+ $/, 'only when it began is kept');
  person = null;
  for (const turn of [1, 2]) {
    await page.reload();
    await notice(page).waitFor();
    assert.equal(await notice(page).isVisible(), true, `reload ${turn}`);
  }
  person = PEOPLE.guest;
  await page.reload();
  await notice(page).waitFor();
  person = null;
  await page.reload();
  await ready(page);
  await signIn(page, 'ana');
  await page.waitForFunction(() => document.getElementById('account-role')?.textContent === 'ana');
  await settle(page);
  assert.equal(await notice(page).count(), 0);
  await context.close();
});

test('a second sign-in step can be answered over the box', LIMIT, async () => {
  const { context, page } = await start('ana');
  person = null;
  await use(page);
  await signIn(page, 'codes');
  await page.getByLabel('Code from your authenticator app').fill('123456');
  await page.getByRole('dialog', { name: 'Enter your code' }).getByRole('button', { name: 'Sign in' }).click();
  await notice(page).waitFor({ state: 'detached' });
  await context.close();
});

test('a link from a mail works in front of the box, and the box stays after it', LIMIT, async () => {
  const { context, page } = await start('ana');
  person = null;
  const mailed = async (kind) => { await page.goto('about:blank'); await page.goto(`${APP}#${kind}=app_accounts.${'a'.repeat(64)}`); await notice(page).waitFor(); };
  await mailed('verify');
  const verified = page.getByRole('dialog', { name: 'Email address' });
  await verified.getByText('Your email address is confirmed.').waitFor();
  await verified.getByRole('button', { name: 'Continue' }).click();
  await mailed('reset');
  const panel = page.getByRole('dialog', { name: 'Choose a new password' });
  await panel.getByLabel('New password (at least 8 characters)').fill(['another', 'word'].join('-'));
  await panel.getByRole('button', { name: 'Change password' }).click();
  await panel.getByText('Password changed.').waitFor();
  assert.equal(passwords.length, 1);
  await panel.getByRole('button', { name: 'Continue' }).click();
  await signIn(page, 'ana');
  await page.waitForFunction(() => document.getElementById('account-role')?.textContent === 'ana');
  await context.close();
});

test('an agent that is gone keeps nobody out: Use another account signs in to the app itself', LIMIT, async () => {
  const { context, page } = await start('ana');
  await page.evaluate(() => localStorage.setItem('app.account-sign-in', `${Date.now()} gone-agent`));
  await page.goto('about:blank');
  person = null;
  await page.goto(APP);
  await notice(page).waitFor();
  await signIn(page, 'ana');
  await notice(page).getByText('Incorrect username or password').waitFor();
  await notice(page).getByRole('button', { name: 'Use another account' }).click();
  await notice(page).getByText('Incorrect username or password').waitFor({ state: 'hidden' });
  await page.waitForFunction(() => document.querySelectorAll('dialog#app-restricted-overlay').length === 1);
  assert.equal(await notice(page).getByRole('button', { name: 'Use another account' }).count(), 0);
  await signIn(page, 'ana');
  await page.waitForFunction(() => document.getElementById('account-role')?.textContent === 'ana');
  await context.close();
});

test('a form that did not load leaves nothing behind, and the box comes at the next try', LIMIT, async () => {
  const { context, page } = await start('ana');
  await page.route('**/sign-in.html', (route) => route.fulfill({ status: 502, body: 'Bad gateway' }));
  person = null;
  await use(page);
  await settle(page);
  assert.equal(await notice(page).count(), 0);
  await page.unroute('**/sign-in.html');
  await use(page);
  await page.evaluate(() => document.dispatchEvent(new Event('visibilitychange')));
  await notice(page).waitFor();
  assert.equal(await notice(page).count(), 1);
  await context.close();
});

test('the box gives the reason the app knows', LIMIT, async () => {
  const { context, page } = await start('ana');
  // As after a changed password: the page also notices the end by itself, and may show the box before it reloads.
  person = null;
  await page.evaluate(() => {
    window.before = true;
    window.dispatchEvent(new CustomEvent('v3-account-signed-out', { detail: { message: 'Password changed. Sign in again.' } }));
    void fetch('/api/v3/notifications/counts');
  });
  await page.waitForFunction(() => !window.before);
  await notice(page).getByText('Password changed. Sign in again.').waitFor();
  await context.close();
});

test('Sign out in a chat outside the app is the person\'s own too; in a frame it leads to the app', LIMIT, async () => {
  const { context, page } = await start('ana');
  const chat = await context.newPage();
  // A page of this address without the app; `frame` draws the same inside one.
  const card = (frame) => chat.evaluate(async (framed) => {
    let view = window;
    if (framed) {
      const frame = Object.assign(document.createElement('iframe'), { src: location.href });
      document.body.append(frame);
      await new Promise((resolve) => { frame.onload = resolve; });
      view = frame.contentWindow;
    }
    const slot = view.document.createElement('div');
    view.document.body.append(slot);
    view.slot = slot;
    await view.eval(`import('/web/chat/core/sign-in-panel.js').then((panel) => panel.openChatSignIn({ querySelector: (name) => (name === '#chat-action-panel' ? window.slot : null) }, { agentId: 'shared_default' }))`);
    return slot.innerText;
  }, frame);
  await chat.goto(APP.replace('/app', '/web/shell/sign-in/sign-in.html'));
  const framed = await card(true);
  assert.match(framed, /Open the app/);
  assert.doesNotMatch(framed, /Sign out\n|^Sign out$/m);
  assert.match(await card(false), /Sign out/);
  await chat.getByRole('button', { name: 'Sign out', exact: true }).click();
  await chat.waitForFunction(() => localStorage.getItem('app.account-sign-in') === null);
  await use(page);
  await settle(page);
  assert.equal(person, null, 'signed out');
  assert.equal(await notice(page).count(), 0);
  await context.close();
});

test('two tabs: both show it, and signing in in one clears both', LIMIT, async () => {
  const { context, page } = await start('ana');
  const other = await tab(context);
  person = null;
  for (const each of [page, other]) { await use(each); await notice(each).waitFor(); }
  await signIn(page, 'ana');
  await notice(page).waitFor({ state: 'detached' });
  await notice(other).waitFor({ state: 'detached' });
  await context.close();
});

test('somebody else signs in: every open page starts afresh, without the first person\'s text', LIMIT, async () => {
  const { context, page } = await start('ana');
  const other = await tab(context);
  await page.evaluate(() => { localStorage.setItem('v3.chat.draft.chat-of-ana', 'for Ana only'); window.samePage = true; });
  await other.evaluate(() => { window.samePage = true; });
  person = null;
  await use(page);
  await signIn(page, 'ben');
  for (const each of [page, other]) {
    await each.waitForFunction(() => !window.samePage && document.getElementById('account-role')?.textContent === 'ben');
    assert.equal(await notice(each).count(), 0);
  }
  assert.equal(await page.evaluate(() => localStorage.getItem('v3.chat.draft.chat-of-ana')), null);
  await context.close();
});

// A write as the parts of the app make it: through the shared helper.
const save = (page) => page.evaluate(async () => (await import('/web/shell/api.js')).api('/note', 'PUT', {}).then(() => 'saved', () => 'refused'));

test('an open page that noticed nothing never saves as the next person, and leaves', LIMIT, async () => {
  for (const next of ['ben', 'guest']) {
    const { context, page } = await start('ana');
    assert.equal(await save(page), 'saved');
    await page.evaluate(() => {
      window.samePage = true;
      // A page with unsaved changes asks whether to stay; here it must not.
      window.addEventListener('beforeunload', (event) => { event.preventDefault(); window.name = 'asked'; });
    });
    await page.mouse.click(5, 5);
    // Signed in elsewhere in this browser, without this page hearing of it.
    person = PEOPLE[next];
    assert.equal(await save(page), 'refused');
    if (next === 'ben') {
      await page.waitForFunction(() => !window.samePage && document.getElementById('account-role')?.textContent === 'ben');
      assert.notEqual(await page.evaluate(() => window.name), 'asked');
    } else {
      await notice(page).waitFor();
      assert.equal(await save(page), 'refused');
    }
    assert.deepEqual(written, ['ana'], `nothing was saved as ${next}`);
    await context.close();
  }
});

test('what this browser saved cannot be cleared: the first person\'s page goes all the same', LIMIT, async () => {
  const { context, page } = await start('ana');
  await page.evaluate(() => { window.samePage = true; });
  await context.route(/composer-draft\.js|conversation-cache\.js/, (route) => route.abort());
  await page.evaluate(() => { indexedDB.open = () => ({}); Storage.prototype.removeItem = () => { throw Error('blocked'); }; });
  person = PEOPLE.ben;
  await save(page).catch(() => {});
  await page.waitForFunction(() => !window.samePage);
  await context.close();
});

test('a tab that had not noticed gets the new request token when the same person signed in again elsewhere', LIMIT, async () => {
  const { context, page } = await start('ana');
  const other = await tab(context);
  await other.evaluate(() => { window.addEventListener('v3-csrf-changed', (event) => { window.newToken = event.detail.token; }); });
  person = null;
  await use(page);
  await notice(page).waitFor();
  PEOPLE.ana.csrf_token = 'ana-3';
  await signIn(page, 'ana');
  await other.waitForFunction(() => window.newToken === 'ana-3');
  await context.close();
});

test('a restart, a refused permission, no connection or a wrong password elsewhere never shows it', LIMIT, async () => {
  const { context, page } = await start('ana');
  for (const status of [502, 503, 403]) {
    broken = status;
    await use(page);
    await settle(page);
    assert.equal(await notice(page).count(), 0, String(status));
  }
  broken = 0;
  asked = 0;
  await use(page, '/probe', 1);
  await settle(page);
  assert.ok(asked >= 1, 'a 401 is checked against the sign-in');
  assert.equal(await notice(page).count(), 0, 'signed in still');
  await context.setOffline(true);
  await page.evaluate(() => fetch('/api/v3/notifications/counts').catch(() => {}));
  await settle(page);
  assert.equal(await notice(page).count(), 0, 'offline');
  await context.close();
});

test('an own Sign Out shows it in no tab, nor do a guest and a first-time visitor see it', LIMIT, async () => {
  const { context, page } = await start('ana');
  const other = await tab(context);
  await page.locator('#account-button').click();
  await page.getByRole('button', { name: 'Sign Out' }).click();
  await page.waitForFunction(() => document.getElementById('account-role')?.textContent === 'Not signed in');
  await ready(page);
  await use(other);
  await settle(other);
  for (const each of [page, other]) assert.equal(await notice(each).count(), 0);
  await context.close();
  const visitor = await start(null);
  await settle(visitor.page);
  assert.equal(await notice(visitor.page).count(), 0, 'a first-time visitor');
  person = PEOPLE.guest;
  await visitor.page.reload();
  await ready(visitor.page);
  person = null;
  await use(visitor.page);
  await settle(visitor.page);
  assert.equal(await notice(visitor.page).count(), 0, 'a guest');
  await visitor.context.close();
});

test('where visitors may not use the app, the sign-in screen says it, and opens the app when another tab signs in', LIMIT, async () => {
  const { context, page } = await start('ana', { openMode: false });
  const other = await tab(context);
  person = null;
  await page.reload();
  await page.getByText('You were signed out').waitFor();
  await page.locator('#login-username').waitFor();
  await use(other);
  await signIn(other, 'ana');
  await page.waitForFunction(() => document.getElementById('account-role')?.textContent === 'ana');
  await context.close();
  const fresh = await start(null, { openMode: false });
  assert.equal(await fresh.page.locator('#signed-out-line').isVisible(), false, 'a first visit says nothing');
  await fresh.context.close();
});
