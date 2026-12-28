// Manage account (web/pages/account/): the rows and their states, one open at a time, the Profile form,
// the parts of Password and Authentication, signing other browsers out, the connected outside agents,
// the plan with billing, and what a guest sees. The real
// page with the app's own stylesheets, on a phone and on a computer; the server is a fake.
import test from 'node:test';
import assert from 'node:assert/strict';
import { createServer } from 'node:http';
import { readFile } from 'node:fs/promises';
import { fileURLToPath } from 'node:url';
import path from 'node:path';

const ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '../../..');
const { chromium } = await import(process.env.PLAYWRIGHT_MODULE || 'playwright');
const TYPES = { '.js': 'text/javascript', '.css': 'text/css', '.json': 'application/json', '.html': 'text/html' };
const links = (await readFile(path.join(ROOT, 'web/index.html'), 'utf8')).match(/<link rel="stylesheet"[^>]*>/g).join('');
const FIXTURE = `<!doctype html><html lang="en"><head><meta name="viewport" content="width=device-width,initial-scale=1">${links}</head>
<body style="overflow:auto"><div id="tab-account" class="page-mount" style="padding:16px"></div><script src="/web/vendor/lucide/lucide.min.js"></script></body></html>`;
const server = createServer(async (request, response) => {
  const { pathname } = new URL(request.url, 'http://127.0.0.1');
  if (pathname === '/fixture') { response.writeHead(200, { 'content-type': 'text/html' }); response.end(FIXTURE); return; }
  try {
    const file = path.resolve(ROOT, '.' + pathname);
    if (!/^\/(web|config)\//.test(file.slice(ROOT.length))) throw Error('outside');
    const body = await readFile(file);
    response.writeHead(200, { 'content-type': TYPES[path.extname(file)] || 'application/octet-stream' });
    response.end(body);
  } catch { response.writeHead(404); response.end(); }
});
await new Promise((resolve) => server.listen(0, '127.0.0.1', resolve));
const browser = await chromium.launch({ headless: true, executablePath: process.env.CHROMIUM_PATH, args: ['--no-sandbox'] });
test.after(async () => { await browser.close(); await new Promise((resolve) => server.close(resolve)); });

const PHONE = 390, COMPUTER = 1280, NOW = Math.floor(Date.now() / 1000), DAY = 86400;

/** The answers for one account. `over` replaces parts of it. */
const account = (over = {}) => ({
  me: { user: 'mira', user_id: 'u1', display_name: 'Mira', role: 'user', time_zone: 'UTC', time_zone_source: 'manual', csrf_token: 'token' },
  email: { mail_set_up: true, email: 'mira@example.com', pending: null, here: true, ended: null },
  factors: { passkeys: 0, totp: false, recovery_codes_left: 0 }, passkeys: [], days: 30,
  sessions: [{ id: 's1', current: true, user_agent: 'Mozilla/5.0 (Windows NT 10.0) Chrome/131.0 Safari/537.36', created_at: NOW, expires_at: NOW + 30 * DAY },
    { id: 's2', user_agent: 'Mozilla/5.0 (iPhone; CPU iPhone OS 18_2) Version/18.2 Safari/604.1', created_at: NOW - 3 * DAY, expires_at: NOW + 27 * DAY },
    { id: 's3', user_agent: 'Mozilla/5.0 (X11; Linux x86_64) Firefox/133.0', created_at: NOW - 9 * DAY, expires_at: NOW + 21 * DAY }],
  outside: { available: false, more: false, connections: [] },
  plan: { tier: 'free', name: 'Free', until: null, source: '' }, billing: { configured: false }, link: null,
  ...over,
});
/** Four connections: in use, one the person stopped with its second way, and one whose app made up its name. */
const connected = () => {
  const one = (id, over) => ({ id, name: 'Claude', host: 'claude.ai', checked: true, agent_name: 'Helper', way: 'mcp_agent',
    created_at: NOW - 12 * DAY, last_used_at: NOW - 60, expires_at: NOW + 18 * DAY, paused: null, held: null, ...over });
  const held = () => ({ session_id: 'chat', request_id: 'stop' });
  return { available: true, more: false, connections: [one('c1', {}),
    one('c2', { name: 'ChatGPT', host: 'chatgpt.com', held: held() }), one('c3', { name: 'ChatGPT', host: 'chatgpt.com', way: 'mcp_tools', held: held(), paused: 'level_off' }),
    one('c4', { name: '<b>Bank</b>'.padEnd(80, 'x'), host: 'localhost', checked: false, way: 'a2a', agent_name: null, last_used_at: null, paused: 'no_access' })] };
};
/** Chooses `option` in the dropdown `name`. */
const pick = async (p, name, option) => {
  await p.page.locator('.connected-agents').getByRole('combobox', { name }).last().click();
  await p.page.locator('.ctl-select-option', { hasText: option }).last().click();
};
/** A connection made with a token, without an end. */
const byToken = (id, over) => ({ id, name: 'Freebuff', host: 'Freebuff', checked: true, token: true, agent_name: 'Helper', way: 'mcp_tools',
  created_at: NOW, last_used_at: null, expires_at: null, unused_ends_at: null, paused: null, held: null, ...over });
/** What an owner on Plus with some credit reads while billing is connected. */
const billing = (over = {}, summary = {}) => ({ configured: true, connected: true, test_mode: false,
  offers: [{ code: 'plus_month', kind: 'plus', label: 'Plus, $20.00 a month' }, { code: 'credit_10', kind: 'credit', label: '$10.00' }, { code: 'credit_50', kind: 'credit', label: '$50.00' }],
  summary: { allowance_cents: 1000, allowance_used_cents: 250, period_ends: NOW + 20 * DAY, credit_cents: 730, owed_cents: 0, renewal: 'renews', renewal_at: NOW + 20 * DAY, purchases_blocked: false, ...summary }, ...over });
const PLUS = { tier: 'plus', name: 'Plus', until: NOW + 20 * DAY, source: 'paid' };
const GUEST = { me: { user: 'guest-1', user_id: 'g1', display_name: 'Guest', role: 'guest', csrf_token: 'token' } };

function answer(s, method, route, body) {
  const no = (status, error) => ({ status, body: { error } });
  const ok = (value = {}) => ({ status: 200, body: value });
  const guest = s.me.role === 'guest', session = route.match(/^\/auth\/sessions\/(.+)$/);
  // The server gives a guest none of these.
  if (guest && /^\/(plan|billing|models|outside-|auth\/(email|second-factors|passkeys|time-zone))/.test(route)) return no(403, 'Not for guests');
  const outside = route.match(/^\/outside-connections\/(.+)$/), going = route.match(/^\/outside-agents\/chats\/(.+)\/continue$/);
  if (s.broken && route.startsWith('/outside-')) return no(503, 'The app is busy. Try again.');
  if (outside) {
    if (!s.outside.connections.some((c) => c.id === outside[1])) return no(404, 'Connection not found');
    s.outside.connections = s.outside.connections.filter((c) => c.id !== outside[1]);
    return ok({ ended: true, stopping: Boolean(s.stopping) });
  }
  if (going) {
    const held = s.outside.connections.filter((c) => c.held?.session_id === going[1] && c.held.request_id === body.request_id);
    if (!held.length) return no(404, 'Session not found');
    for (const one of held) one.held = null;
    return ok({ state: 'completed' });
  }
  if (method === 'DELETE' && session) { s.sessions = s.sessions.filter((x) => x.id !== session[1]); return ok(); }
  switch (method + ' ' + route) {
    case 'GET /auth/me': return ok(s.me);
    case 'GET /auth/email': return ok(s.email);
    case 'PUT /auth/email': s.email = { ...s.email, pending: 'n\u2022\u2022\u2022@example.net' }; return ok({ message: 'We sent a link.' });
    case 'PUT /auth/profile':
      if (body.username !== s.me.user && body.current_password !== 'right') return no(403, 'Current password is incorrect');
      Object.assign(s.me, { user: body.username, display_name: body.display_name });
      return ok({ user: s.me.user, display_name: s.me.display_name });
    case 'GET /auth/second-factors': return ok(s.factors);
    case 'GET /auth/passkeys': return ok({ passkeys: s.passkeys });
    case 'POST /auth/reauth': s.confirmed = body.password === 'right'; return s.confirmed ? ok() : no(403, 'Current password is incorrect');
    case 'DELETE /auth/totp': s.factors = { ...s.factors, totp: false }; return ok({ csrf_token: 'second' });
    case 'GET /auth/sessions': return ok({ sessions: s.sessions });
    case 'GET /auth/session-policy': return ok({ days: s.days });
    case 'GET /plan': return ok(s.plan);
    case 'GET /billing': return ok(s.billing);
    case 'POST /billing/link': return s.link ? s.link(s) : ok({ url: 'https://pay.example.test/once' });
    case 'GET /push': return ok({ available: false, account: guest });
    case 'GET /browser/devices': return ok({ devices: [] });
    case 'GET /browser/consents': return ok({ consents: [] });
    case 'GET /outside-connections': return ok(s.outside);
    case 'POST /oauth/consent/agents': return ok({ agents: [{ name: 'Helper', short_name: 'helper' }, { name: 'Second', short_name: 'second' }] });
    case 'GET /outside-tokens/ways/helper': return ok({ ways: ['mcp_tools', 'mcp_agent'] });
    case 'GET /outside-tokens/ways/second': return ok({ ways: ['mcp_agent'] });
    case 'POST /outside-tokens':
      if (s.reauth && !s.confirmed) return { status: 403, body: { error: 'Confirm it is you first', reauth: true } };
      s.outside.connections.unshift(byToken('t' + (s.outside.connections.length + 1), { name: body.name, expires_at: body.seconds && NOW + body.seconds, unused_ends_at: body.unused_after && NOW + body.unused_after }));
      return ok({ id: 't', name: body.name, token: 'wat_shown_once', address: 'https://dev.webagent.example/a/helper/mcp', expires_at: body.seconds && NOW + body.seconds });
    case 'POST /outside-tokens/t1/replace': return ok({ id: 't2', name: 'Freebuff', token: 'wat_the_new_one', address: 'https://dev.webagent.example/a/helper/mcp', expires_at: null });
    case 'GET /models/me/models': return ok({ revision: 1, connections: {}, entries: {} });
    default: return no(404, 'Not in this fixture: ' + method + ' ' + route);
  }
}

async function open(width, over) {
  const touch = width < 800, page = await browser.newPage({ viewport: { width, height: 844 }, hasTouch: touch, isMobile: touch });
  const state = account(over), calls = [], errors = [];
  page.on('pageerror', (error) => errors.push(error.message));
  await page.route('**/api/v3/**', async (route) => {
    const request = route.request(), where = new URL(request.url()), body = request.postDataJSON();
    const name = decodeURIComponent(where.pathname.replace('/api/v3', '')), result = answer(state, request.method(), name, body);
    calls.push({ key: request.method() + ' ' + name, body, csrf: request.headers()['x-csrf-token'], status: result.status });
    await route.fulfill({ status: result.status, contentType: 'application/json', body: JSON.stringify(result.body) });
  });
  await page.goto(`http://127.0.0.1:${server.address().port}/fixture`);
  await page.evaluate(async () => (await import('/web/pages/account/page.js')).start(document.getElementById('tab-account')));
  const row = (id) => page.locator(`.account-row[data-row="${id}"]`);
  return { page, state, calls, errors, row,
    writes: () => calls.filter((c) => !c.key.startsWith('GET')),
    toggle: (id) => row(id).locator('.spl-row').click(),
    says: (id, text) => row(id).locator('.account-body').getByText(text).first().waitFor({ timeout: 5000 }),
    shown: () => page.evaluate(() => [...document.querySelectorAll('.account-group')].filter((g) => !g.hidden).map((g) => [g.querySelector('.account-group-title').textContent, ...[...g.querySelectorAll('.account-row')].filter((r) => !r.hidden).map((r) => r.dataset.row)])),
    done: async () => { assert.deepEqual(errors, []); await page.close(); } };
}

for (const width of [PHONE, COMPUTER]) {
  test(`rows show their state and open one at a time at ${width}px`, { timeout: 30000 }, async () => {
    const p = await open(width);
    // Notifications answers "not available" here, so its row is left out.
    assert.deepEqual(await p.shown(), [['You', 'profile', 'security', 'zone'], ['Account', 'plan', 'own'], ['Devices', 'browsers', 'linked']]);
    assert.equal(await p.row('profile').locator('.account-state').textContent(), 'mira@example.com');
    assert.equal(await p.row('browsers').locator('.account-state').textContent(), '3 browsers');
    await p.toggle('zone'); await p.says('zone', 'Your agents use it');
    await p.toggle('browsers'); await p.says('browsers', 'Safari on iPhone');
    assert.deepEqual(await p.page.locator('.account-row.expanded').evaluateAll((rows) => rows.map((r) => r.dataset.row)), ['browsers']);
    assert.equal(await p.row('zone').locator('.account-body').textContent(), '', 'the closed row is emptied');
    assert.equal(await p.row('browsers').locator('.spl-row').getAttribute('aria-expanded'), 'true');
    await p.toggle('browsers');
    assert.equal(await p.page.locator('.account-row.expanded').count(), 0);
    await p.done();
  });

  test(`every open row fits ${width}px, in both themes`, { timeout: 30000 }, async () => {
    const p = await open(width, { factors: { passkeys: 1, totp: true, recovery_codes_left: 2 }, passkeys: [{ id: 'k1', label: 'Work laptop', created_at: 1, last_used_at: 1, possibly_copied: true }] });
    assert.equal(await p.row('security').locator('.account-state.is-warn').textContent(), 'Check a passkey');
    for (const light of [false, true]) {
      await p.page.evaluate((on) => document.body.classList.toggle('light-mode', on), light);
      for (const [id, text] of [['profile', 'Display name'], ['security', 'Recovery codes'], ['zone', 'Your agents use it'], ['browsers', 'Keep new sign-ins for']]) {
        await p.toggle(id); await p.says(id, text);
        const wide = await p.page.evaluate(() => [document.documentElement.scrollWidth, innerWidth]);
        assert.ok(wide[0] <= wide[1], `${id}: nothing sticks out sideways (${wide})`);
        if (width === PHONE) {
          const small = await p.row(id).locator('.account-body button:visible').evaluateAll((all) => all.filter((b) => b.getBoundingClientRect().height < 43.9).map((b) => b.textContent + ' ' + b.getBoundingClientRect().height));
          assert.deepEqual(small, [], id + ': buttons at touch size');
        }
      }
    }
    await p.done();
  });
}

test('Profile: a new name needs nothing more, a new username or email the password', { timeout: 30000 }, async () => {
  const p = await open(PHONE), body = p.row('profile').locator('.account-body');
  await p.toggle('profile'); await p.says('profile', 'Display name');
  const password = body.getByLabel('Current password'), save = body.getByRole('button', { name: 'Save' });
  assert.equal(await password.isVisible(), false);
  await body.getByLabel('Display name').fill('Mira H');
  assert.equal(await password.isVisible(), false, 'a display name alone asks for nothing');
  await save.click(); await p.says('profile', 'Saved');
  assert.deepEqual(p.writes().map((c) => [c.key, c.body, c.csrf]), [['PUT /auth/profile', { username: 'mira', display_name: 'Mira H' }, 'token']]);
  assert.equal(await p.page.locator('.account-who-name').textContent(), 'Mira H');

  await body.getByLabel('Username').fill('mira.h');
  await password.fill('wrong'); await save.click(); await p.says('profile', 'Current password is incorrect');
  assert.equal(p.state.me.user, 'mira', 'nothing is saved');
  await body.getByLabel('Email').fill('new@example.net');
  await password.fill('right'); await save.click(); await p.says('profile', 'Not confirmed');
  assert.deepEqual(p.writes().slice(-2).map((c) => [c.key, c.body]), [
    ['PUT /auth/profile', { username: 'mira.h', display_name: 'Mira H', current_password: 'right' }],
    ['PUT /auth/email', { email: 'new@example.net', current_password: 'right' }]]);
  await p.page.waitForFunction(() => document.querySelector('[data-row="profile"] .account-state').textContent === 'Email not confirmed');
  await p.done();
});

test('Password and Authentication: one part is changed at a time, and the authenticator is a switch', { timeout: 30000 }, async () => {
  const p = await open(COMPUTER, { factors: { passkeys: 0, totp: true, recovery_codes_left: 8 } }), body = p.row('security').locator('.account-body');
  await p.toggle('security'); await p.says('security', 'Recovery codes');
  await body.getByRole('button', { name: 'Change' }).click();
  await body.getByLabel('New password again').waitFor();
  await body.locator('.ac-toggle, label:has(input[type=checkbox])').first().click();
  await p.says('security', 'signs you out everywhere else');
  assert.equal(await body.getByLabel('New password again').count(), 0, 'the password form closed');
  await body.getByLabel('Current password').fill('right'); await body.getByLabel(/^Code from/).fill('123456');
  await body.getByRole('button', { name: 'Turn off' }).click(); await p.says('security', 'The authenticator is off.');
  assert.deepEqual(p.writes().map((c) => [c.key, c.body]), [['POST /auth/reauth', { password: 'right', code: '123456' }], ['DELETE /auth/totp', null]]);
  // The change re-issued this sign-in: the next write carries its new token.
  await p.toggle('profile'); await p.says('profile', 'Display name');
  await p.row('profile').getByLabel('Display name').fill('M'); await p.row('profile').getByRole('button', { name: 'Save' }).click(); await p.says('profile', 'Saved');
  assert.equal(p.writes().at(-1).csrf, 'second');
  await p.done();
});

test('Signed-in browsers: sign out everywhere else asks once and keeps this browser', { timeout: 30000 }, async () => {
  const p = await open(PHONE);
  await p.toggle('browsers'); await p.says('browsers', 'Firefox on Linux');
  await p.row('browsers').getByRole('button', { name: 'Sign out everywhere else' }).click();
  assert.deepEqual(p.writes(), [], 'nothing is sent before the answer');
  await p.page.getByRole('dialog').getByRole('button', { name: 'Sign out', exact: true }).click();
  await p.says('browsers', 'Every other browser is signed out.');
  assert.deepEqual(p.writes().map((c) => c.key), ['DELETE /auth/sessions/s2', 'DELETE /auth/sessions/s3']);
  await p.page.waitForFunction(() => document.querySelector('[data-row="browsers"] .account-state').textContent === '1 browser');
  await p.done();
});

for (const width of [PHONE, COMPUTER]) {
  test(`a guest gets the sign-in form, and nothing is asked that the server refuses guests, at ${width}px`, { timeout: 30000 }, async () => {
    const p = await open(width, GUEST);
    assert.deepEqual(await p.shown(), [['Account', 'zone', 'plan'], ['Devices', 'browsers', 'push', 'linked']]);
    const form = p.page.locator('.account-guest');
    await form.getByLabel('Username').waitFor();
    assert.equal(await form.locator('input[type=password]:visible').count(), 2, 'opened on Create account');
    assert.equal(await p.row('plan').locator('.account-state').textContent(), 'Guest');
    for (const id of ['zone', 'plan']) {
      await p.toggle(id); await p.says(id, id === 'zone' ? 'With an account you can choose another.' : 'Create an account to get one.');
      assert.equal(await p.row(id).locator('.account-body').locator('input,button').count(), 0, id + ' is only words');
    }
    await p.toggle('browsers'); await p.says('browsers', 'Safari on iPhone');
    assert.equal(await p.row('browsers').getByText('Keep new sign-ins for').count(), 0, 'the server fixes how long a guest sign-in lasts');
    assert.deepEqual(p.calls.filter((c) => c.status !== 200), []);
    await p.done();
  });
}

for (const width of [PHONE, COMPUTER]) {
  test(`Connected agents: who, what, until when and why it is paused, at ${width}px in both themes`, { timeout: 30000 }, async () => {
    const p = await open(width, { outside: connected() }), body = p.row('connected').locator('.account-body');
    assert.deepEqual((await p.shown())[1], ['Account', 'plan', 'own', 'connected']);
    assert.equal(await p.row('connected').locator('.account-state.is-warn').textContent(), '2 stopped');
    await p.toggle('connected'); await p.says('connected', 'Asks Helper (MCP)');
    for (const text of ['claude.ai', 'last used just now', 'Uses the tools of Helper (MCP)', 'localhost (not checked)', 'not used yet', 'Asks an agent you cannot use now (A2A)',
      'You stopped it. It can start nothing until you let it continue. Paused: this way in is switched off for you.', 'Paused: you cannot use this agent now.']) assert.ok((await body.textContent()).includes(text), text);
    assert.equal(await body.locator('b').count(), 0, 'a name is never markup');
    for (const light of [false, true]) {
      await p.page.evaluate((on) => document.body.classList.toggle('light-mode', on), light);
      const wide = await p.page.evaluate(() => [document.documentElement.scrollWidth, innerWidth]);
      assert.ok(wide[0] <= wide[1], `nothing sticks out sideways (${wide})`);
      if (process.env.SHOTS) await p.page.screenshot({ path: `${process.env.SHOTS}/connected-${width}-${light ? 'light' : 'dark'}.png`, fullPage: true });
    }
    if (width === PHONE) assert.deepEqual(await body.locator('button:visible').evaluateAll((all) => all.map((b) => b.getBoundingClientRect().height).filter((h) => h < 43.9)), []);
    await p.done();
  });
}

test('Connected agents: Cancel asks first, ends that one and leaves the others', { timeout: 30000 }, async () => {
  const p = await open(PHONE, { outside: connected(), stopping: true }), body = p.row('connected').locator('.account-body');
  await p.toggle('connected'); await p.says('connected', 'Asks Helper (MCP)');
  const press = () => body.getByRole('button', { name: 'Cancel: Claude' }).click();
  await press();
  const dialog = p.page.getByRole('dialog', { name: 'Cancel Claude?' });
  if (process.env.SHOTS) await p.page.screenshot({ path: `${process.env.SHOTS}/connected-cancel.png` });
  await p.page.keyboard.press('Enter');
  await dialog.waitFor({ state: 'detached' });
  assert.deepEqual(p.writes(), [], 'Enter keeps it');
  await press(); await dialog.getByRole('button', { name: 'Cancel connection' }).click();
  await p.says('connected', 'Claude is cancelled. It can start nothing any more');
  assert.deepEqual(p.writes().map((c) => [c.key, c.csrf]), [['DELETE /outside-connections/c1', 'token']]);
  assert.equal(await body.getByText('claude.ai').count(), 0);
  assert.equal(await body.getByRole('button', { name: /^Cancel: ChatGPT/ }).count(), 2);
  await p.done();
});

test('Connected agents: one cancelled elsewhere meanwhile is gone from the list, a failure keeps it', { timeout: 30000 }, async () => {
  const p = await open(COMPUTER, { outside: connected() }), body = p.row('connected').locator('.account-body');
  await p.toggle('connected'); await p.says('connected', 'Asks Helper (MCP)');
  const cancel = async () => { await body.getByRole('button', { name: 'Cancel: Claude' }).click(); await p.page.getByRole('dialog').getByRole('button', { name: 'Cancel connection' }).click(); };
  p.state.broken = true;
  await cancel(); await p.says('connected', 'The app is busy. Try again.');
  assert.equal(await body.getByRole('button', { name: 'Cancel: Claude' }).count(), 1);
  p.state.broken = false;
  p.state.outside.connections.shift();
  await cancel(); await p.says('connected', 'It changed meanwhile. This is the list now.');
  assert.equal(await body.getByText('claude.ai').count(), 0);
  await p.done();
});

test('Connected agents: one that was stopped is let go on, with all its connections', { timeout: 30000 }, async () => {
  const p = await open(PHONE, { outside: connected() }), body = p.row('connected').locator('.account-body');
  await p.toggle('connected'); await p.says('connected', 'You stopped it.');
  await body.getByRole('button', { name: /^Let it continue/ }).first().click();
  await p.says('connected', 'ChatGPT may continue.');
  assert.deepEqual(p.writes().map((c) => [c.key, c.body]), [['POST /outside-agents/chats/chat/continue', { request_id: 'stop' }]]);
  assert.equal(await body.getByRole('button', { name: /^Let it continue/ }).count(), 0);
  await p.page.waitForFunction(() => document.querySelector('[data-row="connected"] .account-state').textContent === '4 connections');
  await p.done();
});

for (const width of [PHONE, COMPUTER]) {
  test(`Connected agents: a token is made, shown once, and listed with its end at ${width}px`, { timeout: 30000 }, async () => {
    const p = await open(width, { outside: { available: true, more: false, connections: [] } }), body = p.row('connected').locator('.account-body');
    await p.toggle('connected'); await p.says('connected', 'None yet.');
    await body.getByRole('button', { name: 'Create a token' }).click();
    await p.says('connected', 'What the app does');
    assert.equal(await body.locator('select[aria-label="Works for"], select').evaluateAll((all) => all.map((one) => one.value).includes(String(7 * 86400))), true, 'a week is preselected');
    await body.getByRole('button', { name: 'Create token' }).click();
    await p.says('connected', 'Give the token a name first.');
    assert.deepEqual(p.writes().filter((c) => c.key === 'POST /outside-tokens'), []);
    await body.getByRole('textbox', { name: 'Name of the app' }).fill('Freebuff');
    await pick(p, 'Works for', 'Custom');
    await body.getByText('Hours', { exact: true }).waitFor();
    if (process.env.SHOTS) await p.page.screenshot({ path: `${process.env.SHOTS}/token-form-${width}.png`, fullPage: true });
    const wide = await p.page.evaluate(() => [document.documentElement.scrollWidth, innerWidth]);
    assert.ok(wide[0] <= wide[1], `nothing sticks out sideways (${wide})`);
    if (width === PHONE) assert.deepEqual(await body.locator('button.btn:visible').evaluateAll((all) => all.map((b) => b.getBoundingClientRect().height).filter((h) => h < 43.9)), []);
    await body.getByRole('button', { name: 'Create token' }).click();
    await p.says('connected', 'wat_shown_once');
    assert.deepEqual(p.writes().find((c) => c.key === 'POST /outside-tokens').body, { agent: 'helper', way: 'mcp_tools', name: 'Freebuff', seconds: 2 * DAY, unused_after: 30 * DAY });
    if (process.env.SHOTS) await p.page.screenshot({ path: `${process.env.SHOTS}/token-made-${width}.png`, fullPage: true });
    await body.getByRole('button', { name: 'Done' }).click();
    await p.says('connected', 'By token');
    await p.says('connected', /Cancels itself on .+ if it is not used before/);
    assert.ok(!(await body.textContent()).includes('wat_'), 'never shown again');
    if (process.env.SHOTS) await p.page.screenshot({ path: `${process.env.SHOTS}/token-list-${width}.png`, fullPage: true });
    await p.done();
  });
}

test('Connected agents: an administrator confirms first, and forever has no end', { timeout: 30000 }, async () => {
  const p = await open(PHONE, { reauth: true, outside: { available: true, more: false, connections: [] } }), body = p.row('connected').locator('.account-body');
  await p.toggle('connected'); await p.says('connected', 'None yet.');
  await body.getByRole('button', { name: 'Create a token' }).click();
  await body.getByRole('textbox', { name: 'Name of the app' }).fill('Freebuff');
  await pick(p, 'Works for', 'Forever');
  await p.says('connected', 'A token without an end date works until you cancel it');
  await body.getByRole('button', { name: 'Create token' }).click();
  await p.says('connected', 'Confirm it is you before you get a token.');
  await body.locator('input[type=password]').fill('right');
  await body.getByRole('button', { name: 'Get the token' }).click();
  await p.says('connected', 'wat_shown_once');
  await p.says('connected', 'It has no end date.');
  await p.done();
});

test('Connected agents: replacing a token asks first and shows the new one', { timeout: 30000 }, async () => {
  const p = await open(COMPUTER, { outside: { available: true, more: false, connections: [byToken('t1', {})] } }), body = p.row('connected').locator('.account-body');
  await p.toggle('connected'); await p.says('connected', 'no end date');
  await body.getByRole('button', { name: /^Replace: Freebuff/ }).click();
  await p.page.getByRole('dialog').getByRole('button', { name: 'Replace token' }).click();
  await p.says('connected', 'wat_the_new_one');
  assert.deepEqual(p.writes().map((c) => c.key), ['POST /outside-tokens/t1/replace']);
  await p.done();
});

test('Connected agents: empty, unreachable, and switched off by the administrator', { timeout: 30000 }, async () => {
  const none = await open(PHONE, { outside: { available: true, more: false, connections: [] } });
  assert.equal(await none.row('connected').locator('.account-state').textContent(), 'None');
  await none.toggle('connected'); await none.says('connected', 'None yet.');
  await none.done();

  const broken = await open(PHONE, { outside: connected(), broken: true });
  assert.equal(await broken.row('connected').locator('.account-state').textContent(), 'Could not load');
  await broken.toggle('connected'); await broken.says('connected', 'The app is busy. Try again.');
  broken.state.broken = false;
  await broken.row('connected').getByRole('button', { name: 'Try again' }).click(); await broken.says('connected', 'Asks Helper (MCP)');
  await broken.done();

  const outside = connected();
  outside.available = false;
  outside.connections = [{ ...outside.connections[0], paused: 'app_off' }];
  const off = await open(PHONE, { outside });
  assert.equal(await off.row('connected').locator('.account-state').textContent(), '1 connection');
  await off.toggle('connected'); await off.says('connected', 'Paused: the administrator switched outside agents off.');
  assert.equal(await off.row('connected').getByRole('button', { name: 'Cancel: Claude' }).count(), 1, 'it can still be cancelled');
  await off.done();
});

for (const width of [PHONE, COMPUTER]) {
  test(`Plan: allowance, credit, renewal and what can be bought, at ${width}px in both themes`, { timeout: 30000 }, async () => {
    const p = await open(width, { plan: PLUS, billing: billing({ test_mode: true }, { owed_cents: 120, renewal: 'payment_failed' }) }), body = p.row('plan').locator('.account-body');
    await p.toggle('plan'); await p.says('plan', '$2.50 of $10.00 used');
    const text = await body.textContent();
    for (const part of ['$7.30', '$1.20', 'Your next purchase pays this first.', 'Payment failed', 'Update your billing details to keep your plan.', 'Billing is in test mode: no real money is taken.']) assert.ok(text.includes(part), part);
    assert.equal(await body.getByRole('button', { name: /^Plus/ }).count(), 0, 'the plan they have is not for sale');
    const credits = body.getByRole('button', { name: '$10.00' });
    assert.equal(await credits.isVisible(), false);
    await body.getByRole('button', { name: 'Buy credits' }).click(); await credits.waitFor();
    for (const light of [false, true]) {
      await p.page.evaluate((on) => document.body.classList.toggle('light-mode', on), light);
      const wide = await p.page.evaluate(() => [document.documentElement.scrollWidth, innerWidth]);
      assert.ok(wide[0] <= wide[1], `nothing sticks out sideways (${wide})`);
      if (process.env.SHOTS) await p.page.screenshot({ path: `${process.env.SHOTS}/plan-${width}-${light ? 'light' : 'dark'}.png`, fullPage: true });
    }
    if (width === PHONE) assert.deepEqual(await body.locator('button:visible').evaluateAll((all) => all.map((b) => b.getBoundingClientRect().height).filter((h) => h < 43.9)), []);
    await p.page.route('https://pay.example.test/**', (route) => route.fulfill({ contentType: 'text/html', body: 'pay here' }));
    await credits.click(); await p.page.waitForURL('https://pay.example.test/once');
    assert.deepEqual(p.writes().map((c) => [c.key, c.body, c.csrf]), [['POST /billing/link', { offer: 'credit_10' }, 'token']]);
    await p.done();
  });
}

test('Plan: Free is offered Plus, and every refusal is shown in the words the server sent', { timeout: 30000 }, async () => {
  const p = await open(PHONE, { billing: billing({}, { allowance_cents: 0, allowance_used_cents: 0, period_ends: null, renewal: 'none', renewal_at: null }) }), body = p.row('plan').locator('.account-body');
  const refuse = (status, error, message) => { p.state.link = () => ({ status, body: { error, message } }); };
  await p.toggle('plan'); await p.says('plan', 'Credit');
  assert.equal(await body.getByText('Monthly allowance').count(), 0);
  const plus = body.getByRole('button', { name: 'Plus, $20.00 a month' });
  refuse(409, 'already_subscribed', 'You already have a plan.');
  await plus.click(); await p.says('plan', 'You already have a plan.');
  refuse(429, 'rate_limited', 'Too many tries. Wait a minute.');
  await body.getByRole('button', { name: 'All billing details' }).click(); await p.says('plan', 'Too many tries. Wait a minute.');
  assert.deepEqual(p.writes().at(-1).body, { details: true });
  refuse(409, 'unknown_offer', 'This is no longer for sale.');
  p.state.billing = billing({ offers: [{ code: 'plus_new', kind: 'plus', label: 'Plus, $25.00 a month' }] }, { renewal: 'none', renewal_at: null });
  await plus.click(); await body.getByRole('button', { name: 'Plus, $25.00 a month' }).waitFor();
  await p.says('plan', 'This is no longer for sale.');
  await p.done();
});

test('Plan: without a connection, for sale to nobody yet, and buying paused', { timeout: 30000 }, async () => {
  const buttons = (p) => p.row('plan').locator('.account-body button').allTextContents();
  const away = await open(COMPUTER, { plan: PLUS, billing: billing({ connected: false, offers: [], summary: null }) });
  await away.toggle('plan'); await away.says('plan', 'Billing is unavailable right now.');
  assert.deepEqual(await buttons(away), []);
  await away.done();

  const unlisted = await open(COMPUTER, { billing: billing({ offers: [] }) });
  await unlisted.toggle('plan'); await unlisted.says('plan', 'Credit');
  assert.deepEqual(await buttons(unlisted), ['All billing details']);
  await unlisted.done();

  const blocked = await open(COMPUTER, { billing: billing({}, { purchases_blocked: true }) });
  await blocked.toggle('plan'); await blocked.says('plan', 'Buying is paused for this account. Contact the administrator.');
  assert.deepEqual(await buttons(blocked), ['All billing details']);
  await blocked.done();

  const none = await open(COMPUTER);
  await none.toggle('plan'); await none.says('plan', 'A smaller server allowance');
  assert.deepEqual(await buttons(none), [], 'without billing nothing about money is shown');
  await none.done();
});
