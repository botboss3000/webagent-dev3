// The Plan panel (web/components/plan-panel/): every state of the plan and of billing in Manage account,
// the way to the payment page and back, the panel on an agent's Dashboard, and that a guest, a member and a
// visitor get none. The real pages with the app's own stylesheets, on a phone and on a computer, dark and
// light; the server is a fake. SHOTS=<folder> keeps a picture of each state.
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
const APP = `<!doctype html><html lang="en"><head><meta name="viewport" content="width=device-width,initial-scale=1">${links}
<link rel="stylesheet" href="/web/pages/agent/dashboard/dashboard.css"></head>
<body style="overflow:auto;background:var(--bg-0)"><div id="tab-account" class="page-mount" style="padding:16px"></div><script src="/web/vendor/lucide/lucide.min.js"></script></body></html>`;
const server = createServer(async (request, response) => {
  const { pathname } = new URL(request.url, 'http://127.0.0.1');
  if (pathname === '/app') { response.writeHead(200, { 'content-type': 'text/html' }); response.end(APP); return; }
  try {
    const file = path.resolve(ROOT, '.' + pathname);
    if (!/^\/(web|config)\//.test(file.slice(ROOT.length))) throw Error('outside');
    const body = await readFile(file);
    response.writeHead(200, { 'content-type': TYPES[path.extname(file)] || 'application/octet-stream' });
    response.end(body);
  } catch { response.writeHead(404); response.end(); }
});
await new Promise((resolve) => server.listen(0, '127.0.0.1', resolve));
const ORIGIN = `http://127.0.0.1:${server.address().port}`;
const browser = await chromium.launch({ headless: true, executablePath: process.env.CHROMIUM_PATH, args: ['--no-sandbox'] });
test.after(async () => { await browser.close(); await new Promise((resolve) => server.close(resolve)); });

const WIDTHS = [390, 1280], NOW = Math.floor(Date.now() / 1000), DAY = 86400, CHAT = '24e7e508-ff12-4dd1-94a6-55e586897b46';
const FREE = { tier: 'free', name: 'Free', until: null, source: '' };
const PLUS = { tier: 'plus', name: 'Plus', until: NOW + 23 * DAY, source: 'paid' };
const GIFT = { tier: 'plus', name: 'Plus', until: null, source: 'grant' };
// Labels, as billing makes them; the amounts here are made up.
const OFFERS = [{ code: 'plus_month', kind: 'plus', label: 'Plus, $11 a month', renews: true }, { code: 'credit_a', kind: 'credit', label: '$3 credit', renews: false },
  { code: 'credit_b', kind: 'credit', label: '$13 credit', renews: false }, { code: 'credit_other', kind: 'credit', label: 'Other amount, $3 to $90', renews: false }];
const NOTHING = { as_of: NOW, source: 'none', allowance_cents: 0, allowance_used_cents: 0, credit_cents: 0, owed_cents: 0, ready_cents: 0, period_ends: null, renewal: 'none', renewal_at: null, purchases_blocked: false };
const PAID = { ...NOTHING, source: 'paid', allowance_cents: 1000, allowance_used_cents: 250, credit_cents: 730, ready_cents: 12, period_ends: NOW + 20 * DAY, renewal: 'renews', renewal_at: NOW + 20 * DAY };
// A summary kept from before billing said what keeping chats ready costs.
const { ready_cents, ...OLDER } = PAID;
const READY = 'Keeping chats ready between messages';
const billing = (summary, over = {}) => ({ configured: true, connected: true, test_mode: false, offers: OFFERS, summary, ...over });
const OFF = { configured: false, connected: false, test_mode: false, offers: [], summary: null };
const BUY = OFFERS.map((offer) => offer.label), CREDITS = BUY.slice(1), DETAILS = 'Billing details';

/** Every state of the panel: [name, plan, billing, the closed row's words, what it says, what it never says, its buttons]. */
const STATES = [
  ['billing-off-free', FREE, OFF, 'Free', ['A smaller server allowance'], ['$', 'Credit', 'illing'], []],
  ['billing-off-plus', GIFT, OFF, 'Plus', ['A larger server allowance', 'No end date'], ['$', 'Credit', 'illing'], []],
  ['billing-off-administrator', { tier: 'administrator', name: 'Administrator', until: null, source: '' }, OFF, 'Administrator', ['No plan limits.'], ['$', 'illing'], []],
  ['free', FREE, billing(NOTHING), 'Free', ['Pays for catalog models.', '$0.00'], ['allowance.', 'of $0', 'Renews', 'Owed', READY], [...BUY, DETAILS]],
  ['free-never-heard', FREE, billing(null), 'Free', [], ['$0', 'Credit'], [...BUY, DETAILS]],
  ['free-with-credit', FREE, billing({ ...NOTHING, credit_cents: 730 }), 'Free, $7.30 credit', ['$7.30'], ['Monthly allowance', 'of $0'], [...BUY, DETAILS]],
  ['free-owes', FREE, billing({ ...NOTHING, owed_cents: 120 }), '!$1.20 owed', ['Owed', '$1.20', 'Your next purchase pays this first.'], ['Monthly allowance'], [...BUY, DETAILS]],
  ['plus-renews', PLUS, billing(PAID), 'Plus, $2.50 of $10.00', ['$2.50 of $10.00 used', 'Resets', 'Credit', '$7.30', 'Used after the allowance.', 'Renews', READY, '$0.12', 'In the last 30 days. Included in the amounts above.'], ['Until', 'Owed', 'Plan ends'], [...CREDITS, DETAILS]],
  ['plus-older-summary', PLUS, billing(OLDER), 'Plus, $2.50 of $10.00', ['$7.30', 'Renews'], [READY, 'NaN', 'last 30 days'], [...CREDITS, DETAILS]],
  ['plus-allowance-used-up', PLUS, billing({ ...PAID, allowance_used_cents: 1000 }), 'Plus, $7.30 credit', ['$10.00 of $10.00 used'], [], [...CREDITS, DETAILS]],
  ['plus-everything-used-up', PLUS, billing({ ...PAID, allowance_used_cents: 1000, credit_cents: 0 }), '!Allowance used up', ['$10.00 of $10.00 used', '$0.00'], [], [...CREDITS, DETAILS]],
  ['plus-ends', PLUS, billing({ ...PAID, renewal: 'ends' }), 'Plus, $2.50 of $10.00', ['Plan ends', 'Cancelled; it stays until then.', 'Until'], ['Renews'], [...CREDITS, DETAILS]],
  ['plus-payment-failed', PLUS, billing({ ...PAID, renewal: 'payment_failed', owed_cents: 120 }, { test_mode: true }), '!Payment failed', ['Payment failed', 'Update your billing details to keep your plan.', '$1.20', 'Billing is in test mode: no real money is taken.'], ['Renews'], [...CREDITS, DETAILS]],
  ['plus-gifted', GIFT, billing({ ...NOTHING, source: 'grant' }), 'Plus', ['No end date', '$0.00'], ['Monthly allowance', 'of $0', 'Renews'], [...CREDITS, DETAILS]],
  ['buying-blocked', FREE, billing({ ...NOTHING, purchases_blocked: true }), 'Free', ['Buying is paused for this account. Contact the administrator.'], [], [DETAILS]],
  ['not-for-sale-to-them', FREE, billing(NOTHING, { offers: [] }), 'Free', ['Credit'], ['paused'], [DETAILS]],
  ['billing-unreachable', PLUS, billing(PAID, { connected: false, offers: [] }), 'Plus, $2.50 of $10.00', ['$7.30', 'Billing is unavailable right now.', 'The figures above are the last ones it sent.', 'Nothing can be bought until it is back.'], [], []],
  ['billing-unreachable-never-heard', FREE, billing(null, { connected: false, offers: [] }), 'Free', ['Billing is unavailable right now.'], ['figures above', '$'], []],
];

function answer(s, method, route) {
  const ok = (body = {}) => ({ status: 200, body }), no = (status, error) => ({ status, body: { error } });
  if (s.me.role === 'guest' && /^\/(plan|billing|models|outside-|auth\/(email|second-factors|passkeys|time-zone))/.test(route)) return no(403, 'Not for guests');
  switch (method + ' ' + route) {
    case 'GET /auth/me': return ok(s.me);
    case 'GET /auth/email': return ok({ mail_set_up: false });
    case 'GET /auth/second-factors': return ok({ passkeys: 0, totp: false, recovery_codes_left: 0 });
    case 'GET /auth/passkeys': return ok({ passkeys: [] });
    case 'GET /auth/sessions': return ok({ sessions: [] });
    case 'GET /plan': return ok(s.plan);
    case 'GET /billing': return s.fault || ok(s.billing);
    case 'POST /billing/link': return s.link?.(s) || ok({ url: 'https://pay.example.test/once' });
    case 'GET /push': return ok({ available: false });
    case 'GET /browser/devices': return ok({ devices: [] });
    case 'GET /browser/consents': return ok({ consents: [] });
    case 'GET /outside-connections': return ok({ available: false, more: false, connections: [] });
    case 'GET /models/me/models': return ok({ revision: 1, connections: {}, entries: {} });
    default: return no(404, 'Not in this fixture: ' + method + ' ' + route);
  }
}

/** Manage account at `address`, on a clock the test moves. */
async function open(width, over = {}, address = '/app?tab=account') {
  const touch = width < 800, context = await browser.newContext({ viewport: { width, height: 844 }, hasTouch: touch, isMobile: touch, reducedMotion: 'reduce' });
  const page = await context.newPage(), calls = [], errors = [];
  const state = { me: { user: 'mira', user_id: 'u1', display_name: 'Mira', role: 'user', time_zone: 'UTC', csrf_token: 'token' }, plan: FREE, billing: OFF, ...over };
  await page.clock.install();
  page.on('pageerror', (error) => errors.push(error.message));
  await page.route('**/api/v3/**', async (route) => {
    const request = route.request(), name = new URL(request.url()).pathname.replace('/api/v3', ''), result = answer(state, request.method(), name);
    calls.push({ key: request.method() + ' ' + name, body: request.postDataJSON(), csrf: request.headers()['x-csrf-token'] });
    await route.fulfill({ status: result.status, contentType: 'application/json', body: JSON.stringify(result.body) });
  });
  await page.route('https://pay.example.test/**', (route) => route.fulfill({ contentType: 'text/html', body: 'pay here' }));
  const row = page.locator('.account-row[data-row="plan"]'), body = row.locator('.account-body');
  const p = { page, state, calls, errors, row, body, width,
    async go(to) {
      await page.goto(ORIGIN + to);
      await page.evaluate(async () => (await import('/web/pages/account/page.js')).start(document.getElementById('tab-account')));
      await page.waitForFunction(() => !document.querySelector('.account-row[data-row="plan"] .account-state.sk-shimmer'));
    },
    says: (text) => body.getByText(text).first().waitFor({ timeout: 5000 }),
    text: () => body.innerText(),
    opened: () => row.locator('.spl-row').getAttribute('aria-expanded').then((value) => value === 'true'),
    toggle: async () => { await row.locator('.spl-row').click(); await body.locator('.plan-panel').waitFor(); },
    closedRow: async () => { const figure = row.locator('.account-state'); return (await figure.evaluate((n) => n.classList.contains('is-warn')) ? '!' : '') + await figure.textContent(); },
    buttons: () => body.locator('button').allTextContents(),
    done: async () => { assert.deepEqual(errors, []); await context.close(); } };
  await p.go(address);
  return p;
}

/** Nothing sticks out, a finger can hit every button, and a picture in each theme. */
async function look(p, name, area = '.plan-panel') {
  for (const theme of ['dark', 'light']) {
    await p.page.evaluate((light) => document.body.classList.toggle('light-mode', light), theme === 'light');
    const wide = await p.page.evaluate(() => [document.documentElement.scrollWidth, innerWidth]);
    assert.ok(wide[0] <= wide[1], `${name}: nothing sticks out sideways (${wide})`);
    if (process.env.SHOTS) {
      await p.page.mouse.move(0, 0);
      await p.page.screenshot({ path: `${process.env.SHOTS}/${name}-${p.width}-${theme}.png`, fullPage: true, animations: 'disabled' });
    }
  }
  if (p.width === 390 && area) assert.deepEqual(await p.page.locator('.plan-actions button, .plan-notice a').evaluateAll((all) => all.map((b) => b.getBoundingClientRect().height).filter((h) => h < 43.9)), [], name);
}

for (const width of WIDTHS) {
  test(`every state of the plan and of billing, at ${width}px`, { timeout: 120000 }, async () => {
    for (const [name, plan, bill, closed, says, never, buttons] of STATES) {
      const p = await open(width, { plan, billing: bill });
      assert.equal(await p.closedRow(), closed, name);
      assert.equal(await p.opened(), false, name + ': the row opens by itself only on the way back');
      await p.toggle();
      const text = await p.text();
      for (const part of says) assert.ok(text.includes(part), `${name} says "${part}": ${text}`);
      for (const part of never) assert.ok(!text.includes(part), `${name} does not say "${part}": ${text}`);
      assert.deepEqual(await p.buttons(), buttons, name);
      await look(p, name);
      await p.done();
    }
  });

  test(`credit bought from a chat: confirmed, the new balance, and back to the chat, at ${width}px`, { timeout: 60000 }, async () => {
    const p = await open(width, { plan: PLUS, billing: billing(PAID) }, `/app?tab=account&billing=buy&session_id=${CHAT}`);
    await p.says('$7.30');
    assert.equal(await p.opened(), true, 'Add credit opens the row');
    assert.equal(new URL(p.page.url()).search, `?tab=account&session_id=${CHAT}`, 'a reload does not open it again');
    await p.body.getByRole('button', { name: '$3 credit' }).click();
    await p.page.waitForURL('https://pay.example.test/once');
    assert.deepEqual(p.calls.filter((c) => !c.key.startsWith('GET')), [{ key: 'POST /billing/link', body: { offer: 'credit_a' }, csrf: 'token' }]);

    await p.go('/app?tab=account&billing=done');
    await p.says('Confirming your payment');
    assert.equal(await p.opened(), true);
    assert.deepEqual(await p.buttons(), [], 'nothing is sold while a payment is being confirmed');
    assert.equal(new URL(p.page.url()).search, '?tab=account');
    await look(p, 'payment-confirming');
    // A reload while it waits goes on waiting; a use of the balance is no payment.
    await p.go('/app?tab=account');
    p.state.billing = billing({ ...PAID, credit_cents: 725 });
    await p.page.clock.runFor(3500); await p.says('$7.25'); await p.says('Confirming your payment');
    p.state.billing = billing({ ...PAID, credit_cents: 1025 });
    await p.page.clock.runFor(3500); await p.says('Payment received'); await p.says('Your credit is $10.25 now.');
    const back = p.body.getByRole('link', { name: 'Back to the chat' });
    assert.equal(await back.getAttribute('href'), `/app?session_id=${CHAT}`);
    assert.deepEqual(await p.buttons(), [...CREDITS, DETAILS]);
    await look(p, 'payment-received');
    const asked = p.calls.length;
    await p.page.clock.runFor(60000);
    assert.equal(p.calls.length, asked, 'a confirmed payment is not asked for again');
    await p.go('/app?tab=account');
    assert.equal(await p.opened(), false, 'said once');
    await p.done();
  });

  test(`a slow and a cancelled payment have their own words, at ${width}px`, { timeout: 60000 }, async () => {
    const p = await open(width, { billing: billing(NOTHING) }, `/app?tab=account&session_id=${CHAT}`);
    await p.toggle();
    await p.body.getByRole('button', { name: /^Plus/ }).click(); await p.page.waitForURL('https://pay.example.test/once');
    await p.go('/app?tab=account&billing=done'); await p.says('Confirming your payment');
    // The plan and its money arrive one after the other; only both are the purchase.
    p.state.plan = PLUS; await p.page.clock.runFor(3500); await p.says('A larger server allowance');
    assert.ok((await p.text()).includes('Confirming your payment'));
    p.state.plan = FREE;
    await p.page.clock.runFor(62000); await p.says('Your payment is taking longer than usual');
    const text = await p.text();
    assert.ok(text.includes('there is no need to pay again') && !text.includes('Confirming your payment'), text);
    await look(p, 'payment-slow');
    p.state.plan = PLUS; p.state.billing = billing(PAID);
    await p.page.clock.runFor(15500); await p.says('You are on Plus now.');
    assert.equal(await p.closedRow(), 'Plus, $2.50 of $10.00', 'the row above says it too');
    await look(p, 'payment-received-plus');

    await p.body.getByRole('button', { name: '$13 credit' }).click(); await p.page.waitForURL('https://pay.example.test/once');
    await p.go('/app?tab=account'); await p.says('Payment not completed');
    assert.ok((await p.text()).includes('Nothing was added to your account.'));
    assert.deepEqual(await p.buttons(), [...CREDITS, DETAILS], 'it can be tried again at once');
    await look(p, 'payment-cancelled');

    // Back from the billing details there is nothing to say; the row is open.
    await p.body.getByRole('button', { name: DETAILS }).click(); await p.page.waitForURL('https://pay.example.test/once');
    assert.deepEqual(p.calls.filter((c) => c.key.startsWith('POST')).at(-1).body, { details: true });
    await p.go('/app?tab=account'); await p.says('Credit');
    assert.equal(await p.opened(), true); assert.equal(await p.body.locator('.plan-notice').count(), 0);
    await p.done();
  });

  test(`a payment this browser knows nothing about, at ${width}px`, { timeout: 30000 }, async () => {
    const p = await open(width, { plan: PLUS, billing: billing(PAID) }, '/app?tab=account&billing=done');
    await p.says('Thank you'); await p.says('change by themselves once your payment is confirmed');
    await look(p, 'payment-unknown');
    p.state.billing = billing({ ...PAID, credit_cents: 1030 });
    await p.page.clock.runFor(15500); await p.says('$10.30');
    await p.page.clock.runFor(700000);
    // The last reading's answers arrive in real time, not on the page's clock.
    await new Promise((resolve) => setTimeout(resolve, 500));
    const asked = p.calls.length; await p.page.clock.runFor(60000);
    assert.equal(p.calls.length, asked, 'the reading ends after ten minutes');
    await p.done();
  });
}

test('someone else who signs in on this browser hears nothing of the payment', { timeout: 30000 }, async () => {
  const p = await open(1280, { billing: billing(NOTHING) }); await p.toggle();
  await p.body.getByRole('button', { name: '$3 credit' }).click(); await p.page.waitForURL('https://pay.example.test/once');
  p.state.me = { ...p.state.me, user_id: 'u2' };
  await p.go('/app?tab=account');
  assert.equal(await p.opened(), false);
  await p.done();
});

test('every refusal is shown in the words the server sent', { timeout: 30000 }, async () => {
  const p = await open(390, { billing: billing(NOTHING) }), plus = p.body.getByRole('button', { name: 'Plus, $11 a month' });
  const refuse = (status, error, message) => { p.state.link = () => ({ status, body: { error, message } }); };
  await p.toggle();
  refuse(409, 'already_subscribed', 'You already have a plan.');
  await plus.click(); await p.says('You already have a plan.');
  refuse(429, 'rate_limited', 'Too many tries. Wait a minute.');
  await p.body.getByRole('button', { name: DETAILS }).click(); await p.says('Too many tries. Wait a minute.');
  refuse(504, 'result_unknown', 'Billing is unavailable right now. Try again.');
  await plus.click(); await p.says('Billing is unavailable right now. Try again.');
  assert.equal(await plus.isEnabled(), true);
  await look(p, 'refused');
  refuse(409, 'unknown_offer', 'This is no longer for sale.');
  p.state.billing = billing(NOTHING, { offers: [{ code: 'plus_new', kind: 'plus', label: 'Plus, $12 a month', renews: true }] });
  await plus.click(); await p.body.getByRole('button', { name: 'Plus, $12 a month' }).waitFor();
  await p.says('This is no longer for sale.');
  await p.done();
});

test('figures that cannot be read offer another try', { timeout: 30000 }, async () => {
  const p = await open(390, { fault: { status: 500, body: { error: 'Internal error' } } });
  assert.equal(await p.closedRow(), '!Could not load');
  await p.row.locator('.spl-row').click(); await p.says('Internal error');
  p.state.fault = null; await p.body.getByRole('button', { name: 'Try again' }).click(); await p.says('A smaller server allowance');
  await p.done();
});

/** An agent's Dashboard as the server answers it, for its owner or an administrator who looks at it. */
const dashboard = (own) => ({ viewer_is_owner: own, plan: PLUS, notices: [], resets: { day: NOW + DAY, month: NOW + 9 * DAY }, usage: { today: [], month: [] },
  shared: { runs_at_once: { used: 0, limit: 4 }, compute_seconds_today: { used: 0, limit: 3600 }, storage_bytes: null, agents_owned: { used: 1, limit: 10 }, automations_per_person: null },
  users: { last_30_days: { used: 0, limit: 50 }, at_once: { used: 0, limit: 5 }, levels: [] } });

for (const width of WIDTHS) {
  test(`a guest, a member and a visitor get no plan figures and no buttons, at ${width}px`, { timeout: 60000 }, async () => {
    // Visitors are guests, and members of somebody's agent have an account of their own: they read only their own plan.
    const guest = await open(width, { me: { user: 'guest-1', user_id: 'g1', role: 'guest', csrf_token: 'token' }, billing: billing(PAID) }, '/app?tab=account&billing=done');
    assert.equal(await guest.opened(), false);
    await guest.row.locator('.spl-row').click(); await guest.says('Guests have no plan of their own.');
    assert.equal(await guest.page.locator('.plan-panel, .plan-notice, .plan-actions').count(), 0);
    assert.deepEqual(guest.calls.filter((c) => /plan|billing/.test(c.key)), [], 'nothing is asked for');
    await look(guest, 'guest', null);
    await guest.done();

    const show = async (state) => {
      const p = await open(width), asked = [];
      await p.page.exposeFunction('ask', (route) => { asked.push(route); return state(route); });
      await p.page.evaluate(async () => {
        const { renderDashboard } = await import('/web/pages/agent/dashboard/page.js');
        const request = async (route) => { const { error, ...data } = await window.ask(route); if (error) throw Object.assign(Error(error), { status: 403 }); return data; };
        await renderDashboard(document.getElementById('tab-account'), request, { agentId: 'a1' });
      });
      return { ...p, asked };
    };
    const owner = await show((route) => (route === '/billing' ? billing(PAID) : dashboard(true)));
    assert.ok((await owner.page.locator('.plan-panel').innerText()).includes('$2.50 of $10.00 used'));
    const link = owner.page.getByRole('link', { name: 'Manage account' });
    assert.equal(await link.getAttribute('href'), '/app?tab=account&billing=buy');
    assert.equal(await owner.page.locator('.plan-actions').count(), 0);
    assert.ok(!(await owner.page.locator('.dash-page > .grid').innerText()).includes('Profile page'));
    await look(owner, 'dashboard-owner', null); await owner.done();

    const off = await show((route) => (route === '/billing' ? OFF : dashboard(true)));
    assert.equal(await off.page.getByRole('link', { name: 'Manage account' }).count(), 0, 'nothing to buy, so no way to it');
    assert.ok(!(await off.page.locator('.dash-page > .grid').innerText()).includes('$'));
    await look(off, 'dashboard-billing-off', null); await off.done();

    const other = await show(() => dashboard(false));
    assert.ok(!(await other.page.locator('.dash-page > .grid').innerText()).includes(READY));
    assert.deepEqual(other.asked.filter((route) => /billing/.test(route)), [], "another viewer's billing is not read");
    assert.ok(!(await other.page.locator('.dash-page > .grid').innerText()).includes('$'));
    await look(other, 'dashboard-not-the-owner', null); await other.done();

    // A member is refused the figures (403) and sees the profile card alone, with no error.
    const member = await show((route) => (route.endsWith('/dashboard') ? { error: 'Only the owner may see this' } : {}));
    await member.page.locator('.dash-status:empty').waitFor({ state: 'attached' });
    assert.equal(await member.page.getByText('Dashboard unavailable').count(), 0);
    assert.equal(await member.page.locator('.plan-panel').count(), 0);
    await member.done();
  });
}
