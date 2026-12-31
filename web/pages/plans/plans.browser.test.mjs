// The Plans page (web/pages/plans/): the slider and the cards follow each other and nothing moves while they do, the
// mock Pro never reaches the billing service, buying Plus or credit does, and what a guest and an administrator see.
// The real page with the app's own stylesheets on a phone, a computer and beside the chat; the server is a fake that
// answers the shipped limits.
import test from 'node:test';
import assert from 'node:assert/strict';
import { createServer } from 'node:http';
import { readFile } from 'node:fs/promises';
import { fileURLToPath } from 'node:url';
import path from 'node:path';
import { ANSWERS, LEVELS as PLANS } from '../../components/plan-cards/plan-fixture.mjs';

const ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '../../..');
const { chromium } = await import(process.env.PLAYWRIGHT_MODULE || 'playwright');
const TYPES = { '.js': 'text/javascript', '.css': 'text/css', '.json': 'application/json', '.html': 'text/html' };
const read = (name) => readFile(path.join(ROOT, name), 'utf8');
const FREE = PLANS[0].limits.agent_users, PLUS = PLANS[1].limits.agent_users;
const links = (await read('web/index.html')).match(/<link rel="stylesheet"[^>]*>/g).join('');
const page_ = (theme) => `<!doctype html><html lang="en"><head><meta name="viewport" content="width=device-width,initial-scale=1">${links}</head>
<body class="${theme}" style="overflow:auto"><div class="page-mount" style="padding:var(--page-pad-y) var(--page-pad-x)"></div></body></html>`;
const server = createServer(async (request, response) => {
  const { pathname, searchParams } = new URL(request.url, 'http://127.0.0.1');
  if (pathname === '/fixture') { response.writeHead(200, { 'content-type': 'text/html' }); response.end(page_(searchParams.get('theme'))); return; }
  try {
    const file = path.resolve(ROOT, '.' + pathname);
    if (!ANSWERS[pathname] && !file.startsWith(path.join(ROOT, 'web') + path.sep)) throw Error('outside');
    const body = ANSWERS[pathname] ? JSON.stringify(ANSWERS[pathname]) : await readFile(file);
    response.writeHead(200, { 'content-type': TYPES[path.extname(file)] || 'application/octet-stream' });
    response.end(body);
  } catch { response.writeHead(404); response.end(); }
});
await new Promise((resolve) => server.listen(0, '127.0.0.1', resolve));
const origin = `http://127.0.0.1:${server.address().port}`;
const browser = await chromium.launch({ headless: true, executablePath: process.env.CHROMIUM_PATH, args: ['--no-sandbox'] });
test.after(async () => { await browser.close(); await new Promise((resolve) => server.close(resolve)); });

const OFFERS = [{ code: 'plus_month', kind: 'plus', label: 'Plus, monthly' }, ...['5', '20', 'other'].map((amount) => ({ code: 'credit_' + amount, kind: 'credit', label: amount }))];
/** Opens the page for someone on `tier` ('guest' has no plan, 'signed-out' has no account). `asked` lists the requests that change something. */
async function open({ width = 1280, theme = 'light-mode', tier = 'free', offers = OFFERS, billing = {}, refuse = null } = {}) {
  const touch = width < 500, context = await browser.newContext({ viewport: { width, height: 844 }, hasTouch: touch, isMobile: touch });
  const page = await context.newPage(), asked = [], failed = [];
  page.on('pageerror', (error) => failed.push(String(error)));
  await page.route('**/api/v3/**', (route) => {
    const request = route.request(), at = new URL(request.url()).pathname.replace('/api/v3', '');
    const send = (body, status = 200) => route.fulfill({ status, contentType: 'application/json', body: JSON.stringify(body) });
    if (request.method() !== 'GET') { asked.push([at, request.postDataJSON()]); if (refuse) return send({ message: refuse }, 409); return send({ url: origin + '/web/landing/landing.html' }); }
    if (at === '/plans') return send({ plans: PLANS });
    if (at === '/auth/me' && tier !== 'signed-out') return send({ user_id: 'u', role: tier === 'guest' ? 'guest' : 'member', csrf_token: 'token' });
    if (tier === 'guest' || tier === 'signed-out') { failed.push('a guest asked for ' + at); return send({ error: 'Not for guests' }, 403); }
    if (at === '/plan') return send({ tier, name: tier, until: null, source: 'none' });
    if (at === '/billing') return send({ configured: true, connected: true, offers, summary: { credit_cents: 1240, purchases_blocked: false }, ...billing });
    return send({}, 404);
  });
  await page.goto(`${origin}/fixture?theme=${theme}`);
  if (tier === 'signed-out') await page.evaluate(() => { window.__webagentSignedOut = {}; document.addEventListener('shell:sidebar', () => { window.drawer = true; }); });
  await page.evaluate(async () => { const { start } = await import('/web/pages/plans/page.js'); await start(document.querySelector('.page-mount')); });
  // The UI font arrives after the first paint (font-display: swap); measure with it in place.
  await page.evaluate(async () => { document.body.offsetHeight; await document.fonts.ready; });
  return { page, asked, failed, touch, async close() { assert.deepEqual(failed, []); await context.close(); } };
}
const see = (page) => page.evaluate(() => {
  const all = (s) => [...document.querySelectorAll(s)], place = (e) => { const r = e.getBoundingClientRect(); return [r.x, r.y + scrollY, r.width, r.height].map(Math.round).join(); };
  return { people: document.querySelector('.plan-ask-out').textContent, says: document.querySelector('.plan-ask-fits').textContent,
    fits: all('.plan-card.is-fit').map((card) => card.dataset.plan).join(), places: all('.plan-card').map(place).join(' '), widths: all('.plan-card').map((card) => card.offsetWidth).join(),
    buttons: all('.plan-grid .plan-button').map((b) => b.textContent), wide: document.documentElement.scrollWidth - document.documentElement.clientWidth,
    cut: all('.plan-card *, .plan-ask *, .plan-credit *, .plan-table *').filter((e) => !e.closest('.conn-toggle-wrap') && e.scrollWidth > e.clientWidth + 1 && getComputedStyle(e).display !== 'inline').map((e) => e.className || e.tagName) };
});

for (const [width, theme] of [[1280, 'light-mode'], [620, 'dark-mode'], [390, 'light-mode'], [340, 'dark-mode']]) {
  test(`The slider and the cards follow each other at ${width}px`, { timeout: 40000 }, async () => {
    const { page, touch, close } = await open({ width, theme }), first = await see(page);
    assert.deepEqual([first.wide, first.cut], [0, []], 'nothing sticks out or is cut off');
    await page.locator('.plan-ask-range').focus(); await page.keyboard.press('Home');
    for (const [people, fits, says] of [['20 people', FREE >= 20 ? 'free' : 'plus'], ['100 people', 'plus'], ['500 people', PLUS >= 500 ? 'plus' : 'pro'], ['2,000 people', 'pro'], ['5,000+ people', 'pro', 'Talk to us']]) {
      const now = await see(page), name = { free: 'Free', plus: 'Plus', pro: 'Pro' }[fits];
      assert.deepEqual([now.people, now.fits, now.says], [people, fits, says || name + ' fits best']);
      assert.equal(now.places, first.places, 'the cards keep their places');
      await page.keyboard.press('ArrowRight');
    }
    // A tapped card is highlighted and takes the slider to its nearest number.
    for (const [plan, people] of [['plus', '500 people'], ['free', '20 people'], ['plus', '100 people'], ['pro', '2,000 people']]) {
      const card = page.locator(`[data-plan=${plan}] .plan-lines`); await (touch ? card.tap() : card.click());
      const now = await see(page); assert.deepEqual([now.fits, now.people, now.widths], [plan, people, first.widths]);
    }
    // Yearly changes only a plan with a yearly price, and moves neither the slider nor the highlight.
    await page.locator('[data-period=year]').first().click();
    await page.waitForFunction(() => [...document.querySelectorAll('.plan-price')].map((e) => e.textContent).join('|') === '$0a month|$20a month|$166a month, billed yearly');
    const yearly = await see(page); assert.deepEqual([yearly.fits, yearly.cut], ['pro', []]);
    // The top-ups: the picked amount is on the button, beside what each plan includes.
    await page.locator('[data-amount="5"]').click();
    assert.equal(await page.locator('.plan-credit-buy').textContent(), 'Add $5 credit');
    assert.deepEqual(await page.locator('.plan-credit dd').allTextContents(), ['None', '$15 a month', '$60 a month']);
    await page.locator('[data-amount=other]').click();
    assert.equal(await page.locator('.plan-credit-buy').textContent(), 'Add another amount');
    assert.equal(await page.locator('.plan-credit-amounts [aria-pressed=true]').textContent(), 'Other');
    assert.deepEqual((await see(page)).cut, []);
    await close();
  });
}

test('Plus is bought through the billing service; the mock Pro never reaches it', { timeout: 40000 }, async () => {
  // An offer with its name must not make the mock button buy something.
  const { page, asked, close } = await open({ offers: [...OFFERS, { code: 'pro_month', kind: 'pro', label: 'Pro' }] });
  assert.deepEqual((await see(page)).buttons, ['Your plan', 'Upgrade to Plus', 'Upgrade to Pro']);
  const pro = '[data-plan=pro] .plan-button';
  await page.click(pro);
  assert.equal(await page.locator(pro).textContent(), 'Not on sale yet');
  await page.waitForFunction((at) => document.querySelector(at).textContent === 'Upgrade to Pro' && !document.querySelector(at).disabled, pro);
  assert.deepEqual(asked, []);
  await page.click('[data-plan=plus] .plan-button');
  await page.waitForURL('**/landing.html');
  assert.deepEqual(asked, [['/billing/link', { offer: 'plus_month' }]]);
  await close();
});

test('Each amount buys its own top-up, and is off when the billing service does not sell it', { timeout: 60000 }, async () => {
  const buy = '.plan-credit-buy .plan-button';
  for (const [tier, width, amount] of [['free', 1280, '20'], ['plus', 390, '5'], ['free', 390, 'other']]) {
    const { page, asked, close } = await open({ tier, width });
    await page.click(`[data-amount="${amount}"]`); await page.click(buy);
    await page.waitForURL('**/landing.html');
    assert.deepEqual(asked, [['/billing/link', { offer: 'credit_' + amount }]]);
    await close();
  }
  const { page, asked, close } = await open({ offers: OFFERS.filter((offer) => offer.code !== 'credit_5') });
  assert.equal(await page.locator(buy).isDisabled(), false);
  await page.click('[data-amount="5"]');
  assert.equal(await page.locator(buy).isDisabled(), true);
  assert.deepEqual(asked, []);
  await close();
});

test('What is owed, test mode and a refused purchase are where the buyer looks', { timeout: 60000 }, async () => {
  const buy = '.plan-credit-buy .plan-button', refuse = 'Billing is not available for this account yet.';
  for (const width of [1280, 390]) {
    const { page, asked, close } = await open({ width, refuse, billing: { test_mode: true, summary: { credit_cents: 0, owed_cents: 700, purchases_blocked: false } } });
    assert.equal(await page.locator('.plan-credit-owed').textContent(), 'You owe $7. Your next purchase pays this first.');
    assert.equal(await page.locator('.plans-test').isVisible(), true);
    assert.deepEqual([(await see(page)).wide, (await see(page)).cut], [0, []]);
    await page.click(buy);
    await page.waitForFunction((text) => document.querySelector('.plans-status').textContent === text, refuse);
    const line = await page.locator('.plans-status').evaluate((e) => { const r = e.getBoundingClientRect(); return r.top >= 0 && r.bottom <= innerHeight; });
    assert.equal(line, true, 'the reason is in view');
    assert.equal(await page.locator(buy).isDisabled(), false);
    assert.equal(asked.length, 1);
    await close();
  }
  // Nothing owed, real money, or nothing for sale: neither line.
  for (const options of [{}, { offers: [], billing: { test_mode: true } }]) {
    const { page, close } = await open(options);
    assert.equal(await page.locator('.plan-credit-owed').count(), 0);
    assert.equal(await page.locator('.plans-test').isVisible(), false);
    await close();
  }
});

test('Each person gets the buttons that make sense for them', { timeout: 60000 }, async () => {
  for (const [tier, buttons] of [['plus', ['Switch to Free', 'Your plan', 'Upgrade to Pro']], ['administrator', ['Not needed', 'Not needed', 'Not needed']],
    ['guest', ['Create a free account', 'Create an account', 'Create an account']]]) {
    const { page, close } = await open({ tier });
    assert.deepEqual((await see(page)).buttons, buttons, tier);
    if (tier === 'guest') assert.equal(await page.locator('.plan-credit-buy a').getAttribute('href'), '#/account');
    if (tier === 'administrator') assert.equal(await page.locator('.plan-credit-buy').textContent(), 'Not needed');
    await close();
  }
  // From the landing page's pricing, before signing in: the buttons open the sign-in form, on a phone in its drawer.
  const visitor = await open({ tier: 'signed-out', width: 390 });
  assert.deepEqual((await see(visitor.page)).buttons, Array(3).fill('Sign in or sign up'));
  await visitor.page.tap('[data-plan=plus] .plan-button');
  assert.equal(await visitor.page.evaluate(() => window.drawer), true);
  await visitor.close();
  const notYet = 'Plans cannot be bought on this server yet.';
  for (const [options, says] of [[{ offers: [] }, notYet], [{ billing: { configured: false } }, notYet], [{ billing: { connected: false } }, notYet],
    [{ billing: { summary: { credit_cents: 0, purchases_blocked: true } } }, 'Buying is paused for this account. Contact the administrator.']]) {
    const { page, close } = await open(options);
    assert.equal(await page.locator('[data-plan=plus] .plan-button').isDisabled(), true);
    assert.equal(await page.locator('.plan-credit-buy .plan-button').isDisabled(), true);
    assert.equal(await page.locator('.plans-status').textContent(), says);
    await close();
  }
  const { page, asked, close } = await open({ tier: 'plus' });
  await page.click('[data-plan=free] .plan-button');
  await page.waitForURL('**/landing.html');
  assert.deepEqual(asked, [['/billing/link', { details: true }]]);
  await close();
});
