// The Plans page (web/pages/plans/): the slider and the cards follow each other and nothing moves while they do, the
// mock Pro and top-ups never reach the billing service, buying Plus does, and what a guest and an administrator see.
// The real page with the app's own stylesheets on a phone, a computer and beside the chat; the server is a fake that
// answers the shipped limits.
import test from 'node:test';
import assert from 'node:assert/strict';
import { createServer } from 'node:http';
import { readFile } from 'node:fs/promises';
import { fileURLToPath } from 'node:url';
import path from 'node:path';

const ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '../../..');
const { chromium } = await import(process.env.PLAYWRIGHT_MODULE || 'playwright');
const TYPES = { '.js': 'text/javascript', '.css': 'text/css', '.json': 'application/json', '.html': 'text/html' };
const read = (name) => readFile(path.join(ROOT, name), 'utf8');
const policy = JSON.parse(await read('config/access/policy.json'));
const PLANS = ['free', 'plus'].map((id) => ({ id, name: policy.tier_names[id], limits: { ...policy.tiers[id].owner_limits, sessions: policy.tiers[id].max_sessions,
  daily_turns: policy.tiers[id].daily_turns ?? null, code_hosts: id === 'plus', agents: policy.storage.tiers[id].max_published_agents, storage_mb: policy.storage.tiers[id].user_storage_mb } }));
const FREE = PLANS[0].limits.agent_users, PLUS = PLANS[1].limits.agent_users;
const links = (await read('web/index.html')).match(/<link rel="stylesheet"[^>]*>/g).join('');
const page_ = (theme) => `<!doctype html><html lang="en"><head><meta name="viewport" content="width=device-width,initial-scale=1">${links}</head>
<body class="${theme}" style="overflow:auto"><div class="page-mount" style="padding:var(--page-pad-y) var(--page-pad-x)"></div></body></html>`;
const server = createServer(async (request, response) => {
  const { pathname, searchParams } = new URL(request.url, 'http://127.0.0.1');
  if (pathname === '/fixture') { response.writeHead(200, { 'content-type': 'text/html' }); response.end(page_(searchParams.get('theme'))); return; }
  try {
    const file = path.resolve(ROOT, '.' + pathname);
    if (!/^\/(web|config)\//.test(file.slice(ROOT.length)) || /^\/config\/access\//.test(pathname)) throw Error('outside');
    const body = await readFile(file);
    response.writeHead(200, { 'content-type': TYPES[path.extname(file)] || 'application/octet-stream' });
    response.end(body);
  } catch { response.writeHead(404); response.end(); }
});
await new Promise((resolve) => server.listen(0, '127.0.0.1', resolve));
const origin = `http://127.0.0.1:${server.address().port}`;
const browser = await chromium.launch({ headless: true, executablePath: process.env.CHROMIUM_PATH, args: ['--no-sandbox'] });
test.after(async () => { await browser.close(); await new Promise((resolve) => server.close(resolve)); });

/** Opens the page for someone on `tier` ('guest' has no plan). `asked` lists the requests that change something. */
async function open({ width = 1280, theme = 'light-mode', tier = 'free', offers = [{ what: 'plus_subscription', label: 'Plus, monthly' }] } = {}) {
  const touch = width < 500, context = await browser.newContext({ viewport: { width, height: 844 }, hasTouch: touch, isMobile: touch });
  const page = await context.newPage(), asked = [], failed = [];
  page.on('pageerror', (error) => failed.push(String(error)));
  await page.route('**/api/v3/**', (route) => {
    const request = route.request(), at = new URL(request.url()).pathname.replace('/api/v3', '');
    const send = (body, status = 200) => route.fulfill({ status, contentType: 'application/json', body: JSON.stringify(body) });
    if (request.method() !== 'GET') { asked.push([at, request.postDataJSON()]); return send({ url: origin + '/web/landing/landing.html' }); }
    if (at === '/plans') return send({ plans: PLANS });
    if (at === '/auth/me') return send({ user_id: 'u', role: tier === 'guest' ? 'guest' : 'member', csrf_token: 'token' });
    if (tier === 'guest') { failed.push('a guest asked for ' + at); return send({ error: 'Not for guests' }, 403); }
    if (at === '/plan') return send({ tier, name: tier, until: null, source: 'none' });
    if (at === '/billing') return send({ configured: true, connected: true, offers, summary: { summary: { credit_cents: 1240 } } });
    return send({}, 404);
  });
  await page.goto(`${origin}/fixture?theme=${theme}`);
  await page.evaluate(async () => { const { start } = await import('/web/pages/plans/page.js'); await start(document.querySelector('.page-mount')); });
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
    // Yearly turns on every card at once, and moves neither the slider nor the highlight.
    await page.locator('[data-period=year]').first().click();
    await page.waitForFunction(() => [...document.querySelectorAll('.plan-price')].map((e) => e.textContent).join('|') === '$0a month|$66a month, billed yearly|$166a month, billed yearly');
    const yearly = await see(page); assert.deepEqual([yearly.fits, yearly.cut], ['pro', []]);
    // The top-ups show what an amount adds on each plan.
    await page.locator('[data-amount="100"]').click();
    assert.equal(await page.locator('.plan-credit-adds').allTextContents().then((all) => all.join(' ')), '+200 +1,000 +2,000 +$100 +$100 +$100');
    assert.deepEqual((await see(page)).cut, []);
    await close();
  });
}

test('Plus is bought through the billing service; the mock Pro and top-ups never reach it', { timeout: 40000 }, async () => {
  // Offers with these names must not make a mock button buy something.
  const { page, asked, close } = await open({ offers: [{ what: 'plus_subscription', label: 'Plus' }, { what: 'pro_month', label: 'Pro' }, { what: 'credit_25', label: '$25' }] });
  assert.deepEqual((await see(page)).buttons, ['Your plan', 'Upgrade to Plus', 'Upgrade to Pro']);
  for (const [button, label] of [['[data-plan=pro] .plan-button', 'Upgrade to Pro'], ['.plan-credit-buy .plan-button', 'Add $25 credit']]) {
    await page.click(button);
    assert.equal(await page.locator(button).textContent(), 'Not on sale yet');
    await page.waitForFunction(([at, text]) => document.querySelector(at).textContent === text && !document.querySelector(at).disabled, [button, label]);
  }
  assert.deepEqual(asked, []);
  await page.click('[data-plan=plus] .plan-button');
  await page.waitForURL('**/landing.html');
  assert.deepEqual(asked, [['/billing/link', { what: 'plus_subscription' }]]);
  await close();
});

test('Each person gets the buttons that make sense for them', { timeout: 60000 }, async () => {
  for (const [tier, buttons] of [['plus', ['Switch to Free', 'Your plan', 'Upgrade to Pro']], ['administrator', ['Not needed', 'Not needed', 'Not needed']],
    ['guest', ['Create a free account', 'Create an account', 'Create an account']]]) {
    const { page, close } = await open({ tier });
    assert.deepEqual((await see(page)).buttons, buttons, tier);
    if (tier === 'guest') assert.equal(await page.locator('.plan-credit-buy a').getAttribute('href'), '#/account');
    await close();
  }
  const { page, close } = await open({ offers: [] });
  assert.equal(await page.locator('[data-plan=plus] .plan-button').isDisabled(), true);
  assert.equal(await page.locator('.plans-status').textContent(), 'Plans cannot be bought on this server yet.');
  await close();
});
