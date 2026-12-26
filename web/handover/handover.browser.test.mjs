// The page behind an outside agent's link (web/handover/), against a stub of the server: every
// card, the opened chat with a credential field and its warning, a reload, and the page's end.

import test from 'node:test';
import assert from 'node:assert/strict';
import { createServer } from 'node:http';
import { readFile } from 'node:fs/promises';
import { fileURLToPath } from 'node:url';
import path from 'node:path';

const WEB = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
const { chromium } = await import(process.env.PLAYWRIGHT_MODULE || 'playwright');
const TYPES = { '.html': 'text/html', '.css': 'text/css', '.js': 'text/javascript', '.json': 'application/json', '.svg': 'image/svg+xml', '.woff2': 'font/woff2' };
const SESSION = '11111111-2222-4333-8444-555555555555';
const REQUEST = 'a'.repeat(64);
const VISITOR = {
  who: 'visitor', state: 'waiting', agent_name: 'Helper', outside_name: 'Claude <b>', outside_host: 'claude.ai',
  outside_checked: false, kind: 'credential', need: 'Enter the credential SHOP_KEY', expires_at: 1900000000,
};

// The chat files with only what the page has, as the server sends them, reduced to what these tests
// rest on: the check runs without config/.
const BUTTONS = { order: ['time', 'full_view', 'copy', 'collapse'], more: [] };
const COMPOSER = { rows: { 1: { left: ['chat-options'], center: ['input'], right: ['progress', 'run-activity', 'stop', 'send'] } } };
const LOOK = {
  'chat-footer.json': { surface: { style: 'flat', fill: { light: '#ffffff', dark: 'tint' }, border: 'hairline', margin_px: [0, 8, 8, 8] },
    controls: { 'chat-options': { phone_surface: 'shelf', items: ['attach'] }, input: { label: 'Message', placeholder: 'Send a message', enter_behavior: 'auto' } },
    idle: COMPOSER, compact: COMPOSER, primary: COMPOSER },
  'chat-header.json': { rows: [{ left: [], center: [], right: [] }], controls: {} },
  'chat-messages.json': { user: { surface: { style: 'plain', fill: 'tint', ink: 'auto' } }, agent: { surface: { style: 'plain', fill: null, ink: 'inherit' } }, kinds: {},
    gutters: { enabled: true, user: BUTTONS, agent: BUTTONS } },
  'chat-scroll.json': { user_turn_anchor: { enabled: true } },
  'chat-session.json': { zoom: {}, composer_focus: { new_session: true, existing_session: false } },
  'chat-sessions.json': { menu: { order: [] }, swipe: { order: [] } },
  'chat-shell.json': { surface: { style: 'plain' }, widths: { content_max_width: '100%' }, held: [] },
};

/** The stub's present answers and what it was asked. */
let state;
function reset(change = {}) {
  state = { shown: VISITOR, status: 200, over: false, saved: false, calls: [], ...change };
}

function snapshot() {
  return {
    session: { id: SESSION, agent_id: 'helper', title: 'Claude', status: 'active', revision: 1 }, history_revision: 1,
    messages: [{ id: 'm1', public_id: 'm1', seq: 1, session_id: SESSION, role: 'assistant', content: 'I need the key of your shop.', text: 'I need the key of your shop.', created_at: 1700000000 }],
    runs: [], components: [], artifacts: [], last_seq: 1, queue: [], capabilities: { can_send: true, can_control: true },
    app_view: state.saved ? null : { revision: 1, request: {
      destination: 'credential', actor_id: 'guest', session_id: SESSION, request_id: REQUEST, agent_id: 'helper',
      credential_name: 'SHOP_KEY', credential_label: 'Shop key', credential_origin: 'https://shop.example', expected_revision: 0,
    } },
  };
}

async function serve(request, response) {
  const url = new URL(request.url, 'http://127.0.0.1');
  const json = (status, body) => { response.writeHead(status, { 'content-type': 'application/json' }); response.end(JSON.stringify(body)); };
  if (url.pathname === '/app') { response.writeHead(200, { 'content-type': 'text/html' }); return response.end('The app'); }
  if (url.pathname.startsWith('/api/v3/')) {
    let text = '';
    for await (const chunk of request) text += chunk;
    const route = url.pathname.slice('/api/v3'.length);
    state.calls.push({ method: request.method, route, body: text ? JSON.parse(text) : null, bearer: request.headers.authorization });
    if (route === '/handover/inspect') return json(state.status, state.shown);
    if (route === '/handover/open') return json(200, { session_id: SESSION });
    if (route === '/auth/me' && 'signedIn' in state) return state.signedIn ? json(200, { role: 'user', csrf_token: 'x' }) : json(401, { error: 'Sign in' });
    if (route === '/auth/login') { state.signedIn = true; return json(200, { csrf_token: 'x' }); }
    if (route === '/handover/visit') {
      return json(200, {
        credential: 'wahp_test', expires_at: 1900000000, user_id: 'guest', session_id: SESSION, agent_id: 'helper', request_id: 'r1',
        agent: { name: 'Helper', avatar_color: '', avatar_image: '' }, web_chat: { mobile: LOOK, desktop: LOOK },
      });
    }
    if (request.headers.authorization !== 'Bearer wahp_test' || state.over) return json(401, { error: 'This page has ended.' });
    if (route === '/handover/waiting') return json(200, { waiting: state.saved ? null : { kind: 'credential', need: VISITOR.need } });
    if (route === `/sessions/${SESSION}`) return json(200, snapshot());
    if (route === `/sessions/${SESSION}/events`) { response.writeHead(200, { 'content-type': 'text/event-stream' }); response.write(':ok\n\n'); return undefined; }
    if (route === `/core/vault/${SESSION}/SHOP_KEY`) { state.saved = true; return json(200, { ok: true }); }
    if (route === `/sessions/${SESSION}/visit`) return json(200, {});
    if (route === `/sessions/${SESSION}/controls`) return json(200, {});
    return json(403, { error: 'Not available on this page' });
  }
  try {
    const rel = url.pathname === '/handover' ? '/web/handover/handover.html' : url.pathname;
    const file = path.resolve(WEB, '..', '.' + rel);
    if (!file.startsWith(WEB + path.sep)) throw Error('outside');
    const body = await readFile(file);
    response.writeHead(200, { 'content-type': TYPES[path.extname(file)] || 'application/octet-stream' });
    response.end(body);
  } catch {
    response.writeHead(404);
    response.end('{}');
  }
}

const server = createServer(serve);
await new Promise((resolve) => server.listen(0, '127.0.0.1', resolve));
const origin = `http://127.0.0.1:${server.address().port}`;
const browser = await chromium.launch({ executablePath: process.env.CHROMIUM_PATH || undefined });
test.after(async () => { await browser.close(); server.closeAllConnections(); server.close(); });

const routes = () => state.calls.map((one) => one.route);

for (const [name, viewport] of [['phone', { width: 390, height: 780 }], ['desktop', { width: 1280, height: 800 }]]) {
  for (const colorScheme of ['light', 'dark']) {
    const shot = async (page, what) => {
      if (process.env.SHOTS) await page.screenshot({ path: `${process.env.SHOTS}/${what}-${name}-${colorScheme}.png` });
    };
    const open = async (t, change, hash = '#wahl_secret') => {
      reset(change);
      const context = await browser.newContext({ viewport, colorScheme });
      t.after(() => context.close());
      const page = await context.newPage();
      page.errors = [];
      page.on('pageerror', (error) => page.errors.push(error.message));
      await page.goto(`${origin}/handover${hash}`);
      return page;
    };

    test(`${name}, ${colorScheme}: a visitor sees who asks, opens the chat and saves the credential under the warning`, async (t) => {
      const page = await open(t);
      const button = page.getByRole('button', { name: 'Open' });
      await button.waitFor();
      await shot(page, 'visitor');
      assert.equal(new URL(page.url()).hash, '', 'the secret left the address bar');
      assert.equal(await page.getByRole('heading').innerText(), 'Claude <b> (unverified name) needs you');
      const said = await page.locator('main').innerText();
      for (const part of ['Helper', VISITOR.need, 'Only open this if you asked your assistant to do something.']) assert.ok(said.includes(part), part);
      assert.deepEqual(routes(), ['/handover/inspect'], 'looking uses nothing up');
      const box = await button.boundingBox();
      assert.ok(box.height >= 44 && box.x >= 0 && box.x + box.width <= viewport.width, JSON.stringify(box));

      await button.click();
      const field = page.locator('.chat-action-credential input');
      await field.waitFor();
      const warning = page.locator('.chat-action-credential .chat-action-warning');
      await page.getByText('Waiting for you: ' + VISITOR.need).waitFor();
      await shot(page, 'chat');
      assert.match(await warning.innerText(), /visitor connection of Claude <b> \(address not checked\), not to an account of yours\..*Only continue if you started this yourself\./s);
      const [above, below] = [await warning.boundingBox(), await field.boundingBox()];
      assert.ok(above.y + above.height <= below.y && above.y >= 0, 'the warning stands above the field, in view');
      assert.ok(below.x >= 0 && below.x + below.width <= viewport.width && below.y + below.height <= viewport.height);
      assert.equal(await page.evaluate(() => document.documentElement.scrollWidth <= window.innerWidth), true);

      // A reload in the same tab goes on without the link.
      await page.reload();
      await field.waitFor();
      assert.equal(routes().filter((route) => route === '/handover/visit').length, 1);
      assert.equal(new URL(page.url()).search, '', 'the address names no chat');

      await field.fill('test-value');
      await page.getByRole('button', { name: 'Save' }).click();
      await page.getByText('Shop key saved').waitFor();
      await page.getByText('Nothing is waiting for you now. You can go back to Claude <b>.').waitFor({ timeout: 15_000 });
      await shot(page, 'done');
      const refused = [...new Set(state.calls.filter((one) => !['/handover/inspect', '/handover/visit', '/auth/me'].includes(one.route) && one.bearer !== 'Bearer wahp_test').map((one) => one.route))];
      assert.deepEqual(refused, [], 'every call of the chat carries the page credential');
      assert.deepEqual(page.errors, []);
    });

    test(`${name}, ${colorScheme}: a person with an account is sent to the app`, async (t) => {
      const page = await open(t, { shown: { who: 'account', state: 'waiting' }, signedIn: true });
      const button = page.getByRole('button', { name: 'Open the chat' });
      await button.waitFor();
      await shot(page, 'account');
      await button.click();
      await page.waitForURL(`${origin}/app?session_id=${SESSION}`);
      assert.deepEqual(routes(), ['/handover/inspect', '/auth/me', '/handover/open']);
    });

    test(`${name}, ${colorScheme}: a signed-out person signs in first, and the link is spent after that`, async (t) => {
      const page = await open(t, { shown: { who: 'account', state: 'waiting' }, signedIn: false });
      await page.getByRole('button', { name: 'Open the chat' }).click();
      const user = page.locator('#login-username');
      await user.waitFor();
      await shot(page, 'sign-in');
      assert.ok(!routes().includes('/handover/open'));
      assert.ok(!page.url().includes('#'));
      await user.fill('someone');
      await page.locator('#login-password').fill('any words');
      await page.locator('#login-submit').click();
      await page.waitForURL(`${origin}/app?session_id=${SESSION}`);
      assert.equal(routes().filter((route) => route === '/handover/open').length, 1);
      assert.equal(await page.evaluate(() => sessionStorage.getItem('webagent.handover.link')), null);
    });

    test(`${name}, ${colorScheme}: a refused link says why and offers nothing`, async (t) => {
      const page = await open(t, { status: 410, shown: { error: 'This link was already used. Ask your assistant for a new one.', code: 'link_used' } });
      await page.getByText('This link was already used.').waitFor();
      await shot(page, 'refused');
      assert.equal(await page.getByRole('button').count(), 0);
    });
  }

  const visit = async (t, change) => {
    reset(change);
    const context = await browser.newContext({ viewport });
    t.after(() => context.close());
    const page = await context.newPage();
    await page.goto(`${origin}/handover#wahl_secret`);
    return page;
  };

  test(`${name}: a page that has ended closes the chat and forgets its credential`, async (t) => {
    const page = await visit(t);
    await page.getByRole('button', { name: 'Open' }).click();
    await page.locator('.chat-action-credential input').waitFor();
    state.over = true;
    // The page asks again when it is looked at, and at once hears that it has ended.
    await page.evaluate(() => document.dispatchEvent(new Event('visibilitychange')));
    await page.getByText('This page has ended').waitFor();
    assert.equal(await page.evaluate(() => sessionStorage.getItem('webagent.handover')), null);
    assert.equal(await page.locator('.chat-action-credential').count(), 0);
    await page.reload();
    await page.getByText('This link is not valid.').waitFor();
  });

  // The page's own code first, then the chat's first file after it.
  for (const missing of ['**/web/chat/chat.js', '**/web/chat/chat.html*']) {
    test(`${name}: a chat that cannot be loaded (${missing}) says so and is tried again without the link`, async (t) => {
      const page = await visit(t);
      await page.route(missing, (route) => route.abort());
      await page.getByRole('button', { name: 'Open' }).click();
      const again = page.getByRole('button', { name: 'Try again' });
      await again.waitFor();
      await page.getByRole('heading', { name: 'The chat could not be loaded' }).waitFor();
      // The same after a reload.
      await page.reload();
      await again.waitFor();
      await page.unroute(missing);
      await again.click();
      await page.locator('.chat-action-credential input').waitFor();
      assert.equal(routes().filter((route) => route === '/handover/visit').length, 1);
    });
  }

  test(`${name}: text typed but not sent is not kept in the browser`, async (t) => {
    const page = await visit(t);
    await page.getByRole('button', { name: 'Open' }).click();
    await page.locator('.chat-action-credential input').waitFor();
    // The credential card covers the composer.
    await page.locator('.composer-input').evaluate((field) => {
      field.value = 'not sent';
      field.dispatchEvent(new Event('input', { bubbles: true }));
    });
    assert.equal(await page.evaluate(() => JSON.stringify(localStorage).includes('not sent')), false);
  });

  test(`${name}: a checked address leads the title; without a link nothing is asked`, async (t) => {
    let page = await visit(t, { shown: { ...VISITOR, outside_checked: true } });
    await page.getByRole('heading').filter({ hasText: 'claude.ai, which calls itself Claude <b>, needs you' }).waitFor();
    reset();
    page = await (await page.context().browser().newContext({ viewport })).newPage();
    t.after(() => page.context().close());
    await page.goto(`${origin}/handover`);
    await page.getByText('This link is not valid.').waitFor();
    assert.deepEqual(state.calls, []);
  });
}
