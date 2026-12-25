// Manage account (web/pages/account/): the rows and their states, one open at a time, the Profile form,
// the parts of Password and Authentication, signing other browsers out, and what a guest sees. The real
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
  ...over,
});
const GUEST = { me: { user: 'guest-1', user_id: 'g1', display_name: 'Guest', role: 'guest', csrf_token: 'token' } };

function answer(s, method, route, body) {
  const no = (status, error) => ({ status, body: { error } });
  const ok = (value = {}) => ({ status: 200, body: value });
  const guest = s.me.role === 'guest', session = route.match(/^\/auth\/sessions\/(.+)$/);
  // The server gives a guest none of these.
  if (guest && /^\/(plan|billing|models|auth\/(email|second-factors|passkeys|time-zone))/.test(route)) return no(403, 'Not for guests');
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
    case 'POST /auth/reauth': return body.password === 'right' ? ok() : no(403, 'Current password is incorrect');
    case 'DELETE /auth/totp': s.factors = { ...s.factors, totp: false }; return ok({ csrf_token: 'second' });
    case 'GET /auth/sessions': return ok({ sessions: s.sessions });
    case 'GET /auth/session-policy': return ok({ days: s.days });
    case 'GET /plan': return ok({ tier: 'free', name: 'Free', until: null, source: '' });
    case 'GET /billing': return ok({ configured: false });
    case 'GET /push': return ok({ available: false, account: guest });
    case 'GET /browser/devices': return ok({ devices: [] });
    case 'GET /browser/consents': return ok({ consents: [] });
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
