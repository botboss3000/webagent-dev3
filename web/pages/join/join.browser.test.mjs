// Browser fixture: the join page in the real shell, on a phone and a computer. What it shows a
// person signed in, a visitor, an agent without guests, somebody already in the chat and a dead
// link; that the token leaves the address before anything is asked; and that joining opens the chat.
import test from 'node:test';
import {brand} from '../../shared-assets/brand/brand.js';
import assert from 'node:assert/strict';
import { createServer } from 'node:http';
import { readFile } from 'node:fs/promises';
import { fileURLToPath } from 'node:url';
import path from 'node:path';

const WEB = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..', '..');
const TYPES = { '.html': 'text/html', '.css': 'text/css', '.js': 'text/javascript', '.mjs': 'text/javascript', '.json': 'application/json', '.svg': 'image/svg+xml', '.woff2': 'font/woff2' };
const WORD = 'words-in-the-link';
const LINK = { inviter_name: 'Ann <b>Lee</b>', agent_name: 'Shop helper', agent_avatar: { avatar_color: '#15803D', avatar_image: '' }, whole_history: true, guest_allowed: true, signed_in_as: null, already_in: false };

let server;
let browser;
let world;
let visits = 0;
const reset = (over = {}) => { world = { user: '', link: LINK, dead: false, fail: {}, calls: [], addresses: [], ...over }; };
reset();

test.before(async () => {
  server = createServer(async (request, response) => {
    const url = new URL(request.url, 'http://127.0.0.1');
    // A request the page of an earlier test sent as it closed belongs to no world any more.
    if (request.headers['x-visit'] !== world.visit) { response.writeHead(410); return response.end('{}'); }
    world.addresses.push(request.url + ' ' + (request.headers.referer || ''));
    const json = (status, body) => { response.writeHead(status, { 'content-type': 'application/json' }); response.end(JSON.stringify(body)); };
    if (url.pathname.startsWith('/api/')) {
      const at = url.pathname.replace('/api/v3', '');
      let text = '';
      for await (const chunk of request) text += chunk;
      world.calls.push({ method: request.method, path: at, body: text ? JSON.parse(text) : undefined });
      if (world.fail[at]) { const status = world.fail[at]; delete world.fail[at]; return json(status, { error: 'Refused' }); }
      if (at === '/chat-invitations/preview') return world.dead ? json(404, { error: 'This link doesn\'t work any more' }) : json(200, { ...world.link, signed_in_as: world.link.signed_in_as ?? (world.user || null) });
      if (at === '/auth/guest-login') { world.user = JSON.parse(text).name; return json(200, { ok: true }); }
      if (at === '/chat-invitations/redeem') return world.dead ? json(404, { error: 'This link doesn\'t work any more' }) : json(200, { session_id: 's9', agent_id: 'shop', ...(world.website && { website: world.website }) });
      if (at === '/auth/setup-status') return json(200, { initialized: true });
      if (at === '/auth/access-mode') return json(200, { access_mode: 'registered', guest_access: false });
      if (at.endsWith('/events')) { response.writeHead(200, { 'content-type': 'text/event-stream' }); return response.write(': open\n\n'); }
      if (!world.user) return json(401, { error: 'Sign in required' });
      if (at === '/auth/me') return json(200, { user_id: 'bo', is_admin: false, csrf_token: 'of-' + world.user.length });
      if (at === '/models/agents') return json(200, { agents: [{ id: 'shop', name: 'Shop helper', avatar_color: '#15803D' }] });
      if (at === '/sessions/s9') return json(200, { session: { id: 's9', agent_id: 'shop', title: 'Order 1042', history_revision: 1 }, messages: [{ id: 'm1', seq: 1, role: 'assistant', content: 'It ships on Monday.', created_at: 1766740100 }], first_seq: 1, last_seq: 1, history_revision: 1, runs: [], components: [], access: { can_send: true } });
      return json(200, at.startsWith('/sessions') ? { sessions: [], flags: [], next_offset: null } : {});
    }
    try {
      const file = path.resolve(WEB, '..', '.' + (['/', '/app'].includes(url.pathname) ? '/web/index.html' : url.pathname));
      if (!file.startsWith(WEB + path.sep)) throw Error('outside');
      const bytes = await readFile(file);
      response.writeHead(200, { 'content-type': TYPES[path.extname(file)] || 'application/octet-stream' });
      return response.end(bytes);
    } catch { response.writeHead(404); return response.end('{}'); }
  });
  await new Promise((resolve) => server.listen(0, '127.0.0.1', resolve));
  const { chromium } = await import(process.env.PLAYWRIGHT_MODULE || 'playwright');
  browser = await chromium.launch({ headless: true, executablePath: process.env.CHROMIUM_PATH, args: ['--no-sandbox'] });
});
test.after(async () => { await browser?.close(); server?.closeAllConnections(); server?.close(); });

const asked = (at) => world.calls.filter((call) => call.path === at);

for (const phone of [false, true]) {
  const name = phone ? 'phone' : 'desktop';
  /** Opens the link and runs `run`; the token may be in no address, request line or history entry. */
  async function visit(run, { address = '/app#/join/' + WORD, light = false } = {}) {
    const context = await browser.newContext(phone ? { viewport: { width: 360, height: 740 }, hasTouch: true, isMobile: true } : { viewport: { width: 1200, height: 800 } });
    world.visit = String(++visits);
    try {
      await context.setExtraHTTPHeaders({ 'x-visit': world.visit });
      const page = await context.newPage();
      page.setDefaultTimeout(10000);
      const errors = [];
      page.on('pageerror', (error) => errors.push(error.message));
      page.on('console', (line) => { if (line.text().includes(WORD)) errors.push('the link is in the console'); });
      await page.addInitScript((theme) => { if (!localStorage.getItem('webagent.web.theme')) localStorage.setItem('webagent.web.theme', theme); }, light ? 'light' : 'dark');
      await page.goto(`http://127.0.0.1:${server.address().port}${address}`);
      const card = page.locator('.join-card');
      const shot = async (label) => {
        if (!process.env.SHOTS) return;
        await page.locator('#boot-curtain').waitFor({ state: 'detached' });
        for (const theme of ['dark', 'light']) { await page.evaluate((on) => document.body.classList.toggle('light-mode', on), theme === 'light'); await page.waitForTimeout(80); await page.screenshot({ path: `${process.env.SHOTS}/join-${label}-${name}-${theme}.png` }); }
        await page.evaluate((on) => document.body.classList.toggle('light-mode', on), light);
      };
      const press = (label) => { const target = card.getByRole('button', { name: label, exact: true }); return phone ? target.tap() : target.click(); };
      const clean = async () => assert.equal(await page.evaluate((word) => location.href.includes(word), WORD), false, 'the address keeps no token');
      await run({ page, card, shot, press, clean });
      await clean();
      if (!address.includes('chat_invite')) assert.equal(world.addresses.some((line) => line.includes(WORD)), false, 'no request line or referrer carries the token');
      assert.deepEqual(errors, []);
    } finally { await context.close(); }
  }

  test(`${name}: signed in, one press joins and the chat opens`, async () => {
    reset({ user: 'Bo Berg' });
    await visit(async ({ page, card, shot, press, clean }) => {
      await card.getByRole('heading', { name: 'Ann <b>Lee</b> invites you to a chat with Shop helper' }).waitFor();
      await clean();
      assert.equal(await card.locator('b').count(), 0, 'a name is never markup');
      for (const text of ['You\'ll see everything written so far.', 'The people in the chat see your name. Ann <b>Lee</b> decides what the agent may do.', 'You\'re signed in as Bo Berg.']) assert.equal(await card.getByText(text).isVisible(), true, text);
      assert.equal(asked('/models/agents').length, 0, 'nothing of the app loads behind the page');
      const box = await card.boundingBox();
      assert.ok(box.x >= 0 && box.x + box.width <= (phone ? 360 : 1200));
      await shot('signed-in');
      // A refusal says why and leaves the button; the same request goes again.
      world.fail['/chat-invitations/redeem'] = 429;
      await press('Join chat');
      await card.getByText('Too many tries. Wait a minute and try again.').waitFor();
      await page.route('**/redeem', (route) => route.abort(), { times: 1 });
      await press('Join chat');
      await card.getByText('Couldn\'t join. Try again.').waitFor();
      await press('Join chat');
      await page.locator('.join-page').waitFor({ state: 'detached' });
      assert.equal(await page.evaluate(() => new URLSearchParams(location.search).get('session_id')), 's9');
      await page.getByText('It ships on Monday.').waitFor();
      const bodies = asked('/chat-invitations/redeem').map((call) => call.body);
      assert.equal(bodies.length, 2);
      assert.equal(new Set(bodies.map((body) => body.client_request_id)).size, 1);
      assert.equal(await page.evaluate(() => JSON.stringify({ ...sessionStorage, ...localStorage })).then((kept) => kept.includes(WORD)), false, 'the used link is forgotten');
    });
  });

  test(`${name}: a visitor types a name and joins as a guest`, async () => {
    reset({ link: { ...LINK, whole_history: false } });
    await visit(async ({ page, card, shot, press }) => {
      await card.getByText('You\'ll see the chat from the moment you join.').waitFor();
      await shot('signed-out');
      await press('Continue as guest');
      await card.getByText('Type a name, up to 40 characters.').waitFor();
      assert.equal(asked('/auth/guest-login').length, 0);
      await card.getByLabel('Your name').fill('  Bo  ');
      world.fail['/auth/guest-login'] = 503;
      await press('Continue as guest');
      await card.getByText('This agent is busy. Try again later.').waitFor();
      world.fail['/chat-invitations/redeem'] = 429;
      await press('Continue as guest');
      await card.getByText('Too many tries. Wait a minute and try again.').waitFor();
      await press('Continue as guest');
      await page.locator('.join-page').waitFor({ state: 'detached' });
      assert.deepEqual(asked('/auth/guest-login').map((call) => call.body), Array(2).fill({ invitation: WORD, name: 'Bo' }), 'one guest account for one person');
      await page.getByText('It ships on Monday.').waitFor();
    }, { light: true });
  });

  test(`${name}: without guests the page asks to sign in, and keeps the link for after it`, async () => {
    reset({ link: { ...LINK, guest_allowed: false } });
    await visit(async ({ page, card, shot, press }) => {
      await card.getByText('Sign in to join this chat.').waitFor();
      assert.equal(await card.getByLabel('Your name').count(), 0);
      await shot('no-guests');
      await press('Sign in');
      await page.locator('#login-username').waitFor();
      assert.equal(await page.locator('#guest-login').isVisible(), false);
      // Signing in reloads the page: the invitation is still there.
      world.user = 'Bo Berg';
      await page.reload();
      await card.getByText('You\'re signed in as Bo Berg.').waitFor();
      await press('Not now');
      await page.locator('.join-page').waitFor({ state: 'detached' });
      assert.equal(asked('/chat-invitations/redeem').length, 0);
      assert.equal(await page.evaluate(() => sessionStorage.getItem('v3-join')), null);
    });
  });

  test(`${name}: a guest whose session the app no longer takes signs in`, async () => {
    reset({ user: 'Guest', fail: { '/chat-invitations/preview': 401 } });
    await visit(async ({ page, card, press }) => {
      await card.getByText('Sign in to join this chat.').waitFor();
      await press('Sign in');
      await page.locator('#login-username').waitFor();
      assert.notEqual(await page.evaluate(() => sessionStorage.getItem('v3-join')), null);
    });
  });

  test(`${name}: somebody already in the chat goes straight to it, by an old link too`, async () => {
    reset({ user: 'Bo Berg', link: { ...LINK, already_in: true } });
    await visit(async ({ page }) => {
      await page.getByText('It ships on Monday.').waitFor();
      await page.locator('.join-page').waitFor({ state: 'detached' });
    }, { address: '/app?chat_invite=' + WORD });
  });

  test(`${name}: joined by a link made on a website, the person goes on there or stays`, async () => {
    reset({ user: 'Bo Berg', website: { origin: 'https://shop.example', page: 'https://shop.example/help?from=chat' } });
    await visit(async ({ page, card, shot, press, clean }) => {
      await page.context().route('https://shop.example/**', (route) => route.fulfill({ contentType: 'text/html', body: '<title>Shop</title><p>The shop</p>' }));
      await press('Join chat');
      await card.getByText('It started on shop.example. Go on there: press Connect in the chat on that page.').waitFor();
      await clean();
      await shot('website');
      // A reload asks again instead of calling the used link dead.
      world.link = { ...LINK, already_in: true };
      await page.reload();
      const back = card.getByRole('link', { name: 'Continue on the website', exact: true });
      await back.waitFor();
      let referrer = null;
      page.on('request', (request) => { if (request.url().startsWith('https://shop.example/')) referrer = request.headers().referer || ''; });
      await (phone ? back.tap() : back.click());
      await page.getByText('The shop').waitFor();
      assert.equal(page.url(), 'https://shop.example/help?from=chat#chat-connect');
      assert.equal(referrer, '');
      await page.goBack();
      await press('Stay in ' + brand.name);
      await page.getByText('It ships on Monday.').waitFor();
      assert.deepEqual(await page.evaluate(() => { const { at, ...kept } = JSON.parse(localStorage.getItem('v3-website-return')); return [typeof at, kept, sessionStorage.getItem('v3-join')]; }),
        ['number', { user: 'bo', agent: 'shop', origin: 'https://shop.example', session: 's9' }, null]);
    });
  });

  test(`${name}: a dead link says so, and a failed read can be tried again`, async () => {
    reset({ user: 'Bo Berg', dead: true, fail: { '/chat-invitations/preview': 502 } });
    await visit(async ({ page, card, shot, press }) => {
      await card.getByText('Couldn\'t join. Try again.').waitFor();
      await press('Try again');
      await card.getByRole('heading', { name: 'This link doesn\'t work any more' }).waitFor();
      assert.equal(await card.getByText('Ask the person who sent it for a new one.').isVisible(), true);
      await shot('dead');
      await press(`Go to ${brand.name}`);
      await page.locator('.join-page').waitFor({ state: 'detached' });
      await page.waitForFunction(() => !location.hash.startsWith('#/join'));
    });
  });
}
