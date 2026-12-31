// The page behind an outside agent's link (web/handover/), against a stub of the server: every
// state, the panel that waits (a visitor's and an account's) without the chat's files, the whole
// chat on request, a reload, the countdown that closes the tab, and the page's end.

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
  who: 'visitor', state: 'waiting', agent: { name: 'Helper', avatar_color: '#0F766E', avatar_image: '' }, outside_name: 'Claude <b>', outside_host: 'claude.ai',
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

const NAME = 'Claude <b>';
const ICON = 'data:image/svg+xml;base64,PHN2ZyB4bWxucz0iaHR0cDovL3d3dy53My5vcmcvMjAwMC9zdmciIHdpZHRoPSI0IiBoZWlnaHQ9IjQiPjxyZWN0IHdpZHRoPSI0IiBoZWlnaHQ9IjQiIGZpbGw9IiNkOTc3NTciLz48L3N2Zz4=';
/** What waits, as `?view=panels` sends it. */
function waiting() {
  const { app_view: view } = snapshot();
  return {
    session: { id: SESSION, agent_id: 'helper', title: 'Claude', outside_agent: { name: NAME, way: 'mcp_agent' } }, access: { can_control: true },
    runs: state.approval ? [state.approval] : [], components: state.card ? [state.card] : [],
    app_view: state.shown.who === 'visitor' ? view : null, outside: { held: state.held || null, followed: state.followed === true, name: NAME, host: 'claude.ai',
      checked: state.shown.outside_checked === true || state.checked === true, agent: VISITOR.agent },
  };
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
    if (route === '/auth/me' && 'signedIn' in state) return state.signedIn ? json(200, { role: 'user', user_id: 'someone', csrf_token: 'x' }) : json(401, { error: 'Sign in' });
    if (route === '/auth/login') { state.signedIn = true; return json(200, { csrf_token: 'x' }); }
    if (route === '/handover/visit') {
      return json(200, {
        credential: 'wahp_test', expires_at: 1900000000, user_id: 'guest', session_id: SESSION, agent_id: 'helper', request_id: 'r1',
        agent: { name: 'Helper', avatar_color: '', avatar_image: '' }, web_chat: { mobile: LOOK, desktop: LOOK },
      });
    }
    const signed = state.signedIn && request.headers.authorization === undefined;
    if (signed && state.elsewhere) return json(404, { error: 'Session not found' });
    if (!signed && request.headers.authorization !== 'Bearer wahp_test' || state.over) return json(401, { error: 'This page has ended.' });
    if (route === `/outside-agents/chats/${SESSION}/icon`) return json(200, { icon: ICON });
    if (route === '/handover/waiting') return json(200, { waiting: state.saved ? null : { kind: 'credential', need: VISITOR.need } });
    if (route === `/sessions/${SESSION}`) return json(200, url.search === '?view=panels' ? waiting() : snapshot());
    if (route === `/sessions/${SESSION}/components/pet/answer`) { state.card = null; return json(200, {}); }
    if (route === '/approvals/p1/decision') { state.approval = null; return json(200, {}); }
    if (route === `/outside-agents/chats/${SESSION}/continue`) { state.held = ''; return json(200, {}); }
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
const ACCOUNT = { shown: { who: 'account', state: 'waiting' }, signedIn: true };
const CARD = { revision: 1, component: { id: 'pet', type: 'choice', authority: 'user_reply', title: 'Pet',
  data: { prompt: 'Cat or dog?', options: [{ id: 'a', label: 'Cat' }, { id: 'b', label: 'Dog' }] } } };
const APPROVAL = { id: 'run1', session_id: SESSION, agent_id: 'helper', status: 'waiting_approval',
  pending: { id: 'p1', name: 'file_write', arguments: '{"path":"a.txt"}', call_id: 'c1' } };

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
      await page.addInitScript(() => { window.close = () => { window.closes = (window.closes || 0) + 1; }; });
      await page.goto(`${origin}/handover${hash}`);
      return page;
    };

    test(`${name}, ${colorScheme}: a visitor's link shows at once what waits, and the credential is saved under the warning`, async (t) => {
      const page = await open(t);
      const field = page.locator('.chat-action-credential input');
      await field.waitFor();
      assert.equal(new URL(page.url()).hash, '', 'the secret left the address bar');
      assert.deepEqual(routes().slice(0, 2), ['/handover/inspect', '/handover/visit']);
      const said = await page.locator('main').innerText();
      for (const part of ['For your chat with Helper', 'We could not verify this app. It says its name is “Claude <b>”.']) assert.ok(said.includes(part), part);
      const warning = page.locator('.chat-action-credential .chat-action-warning');
      await shot(page, 'panel');
      assert.equal(await page.getByRole('heading').innerText(), 'An app needs you');
      assert.ok(!routes().some((route) => route.endsWith('/icon')), 'an unproven app shows no picture');
      assert.match(await warning.innerText(), /visitor connection of this app, not to an account of yours\..*Only continue if you started this yourself\./s);
      const [above, below] = [await warning.boundingBox(), await field.boundingBox()];
      assert.ok(above.y + above.height <= below.y && above.y >= 0, 'the warning stands above the field, in view');
      assert.ok(below.x >= 0 && below.x + below.width <= viewport.width && below.y + below.height <= viewport.height);
      assert.equal(await page.evaluate(() => document.documentElement.scrollWidth <= window.innerWidth), true);
      const files = await page.evaluate(() => performance.getEntriesByType('resource').map((one) => new URL(one.name).pathname).filter((file) => file.startsWith('/web/')));
      assert.equal(new Set(files).size, files.length, 'every file is loaded once');
      assert.ok(!files.some((file) => /widget\/window|launcher-look/.test(file)), 'the website widget is not loaded');
      assert.deepEqual(files.filter((file) => /chat\/chat\.|transcript\/transcript|composer|vendor\/(?!fonts)/.test(file)), [], 'none of the chat is loaded');
      // The app's UI font (Lexend, from shell/tokens.css) is fetched like every page's and is not page code.
      const code = files.filter((file) => !file.startsWith('/web/vendor/fonts/'));
      assert.ok(code.length < 41, `${code.length} files`);

      // A reload in the same tab goes on without the link.
      await page.reload();
      await field.waitFor();
      assert.equal(routes().filter((route) => route === '/handover/visit').length, 1);
      assert.equal(new URL(page.url()).search, '', 'the address names no chat');

      await field.fill('test-value');
      await page.getByRole('button', { name: 'Save' }).click();
      await page.getByRole('heading', { name: 'All done' }).waitFor();
      await page.getByText('Go back to your assistant and say that you are done.').waitFor();
      await shot(page, 'done');
      await page.getByRole('button', { name: 'Keep this page open' }).click();

      // The whole chat, on request.
      state.saved = false;
      await page.getByRole('button', { name: 'Open the full chat' }).click();
      await page.getByText('Waiting for you: ' + VISITOR.need).waitFor();
      await page.getByText('I need the key of your shop.').waitFor();
      await field.waitFor();
      await shot(page, 'chat');
      const unproven = [...new Set(state.calls.filter((one) => !['/handover/inspect', '/handover/visit', '/auth/me'].includes(one.route) && one.bearer !== 'Bearer wahp_test').map((one) => one.route))];
      assert.deepEqual(unproven, [], 'every call carries the page credential');
      assert.deepEqual(page.errors, []);
    });

    test(`${name}, ${colorScheme}: a signed-in person answers a question at once and can go to the chat`, async (t) => {
      const page = await open(t, { ...ACCOUNT, checked: true, card: CARD });
      await page.getByText('Cat or dog?').waitFor();
      assert.equal(await page.getByRole('heading').innerText(), 'claude.ai needs you');
      await page.locator('.connect-icon img').first().waitFor();
      assert.deepEqual(routes(), ['/handover/inspect', '/auth/me', '/handover/open', `/sessions/${SESSION}`, `/outside-agents/chats/${SESSION}/icon`]);
      assert.equal(await page.evaluate(() => document.documentElement.scrollWidth <= window.innerWidth), true);
      await shot(page, 'account');
      const full = page.getByRole('link', { name: 'Open the full chat' });
      assert.equal(await full.getAttribute('href'), '/app?session_id=' + SESSION);
      assert.ok((await full.boundingBox()).height >= 44);
      // Without the link's help: the address no longer holds it.
      await page.reload();
      await page.getByText('Dog', { exact: true }).click();
      await page.getByRole('button', { name: 'Submit' }).click();
      await page.getByRole('heading', { name: 'All done' }).waitFor();
      assert.deepEqual(state.calls.find((one) => one.route.endsWith('/pet/answer')).body.answer, { option_id: 'b' });
      assert.equal(await page.getByText('Cat or dog?').isVisible(), false);
      // What is asked next appears by itself.
      state.approval = APPROVAL;
      await page.getByRole('button', { name: 'Approve' }).waitFor();
      await shot(page, 'approval');
      await page.getByRole('button', { name: 'Approve' }).click();
      await page.getByRole('heading', { name: 'All done' }).waitFor();
      state.held = 'stop1';
      await page.getByRole('button', { name: 'Let claude.ai continue' }).waitFor();
      await shot(page, 'stopped');
      await page.getByRole('button', { name: 'Let claude.ai continue' }).click();
      await page.getByRole('heading', { name: 'All done' }).waitFor();
      assert.deepEqual(page.errors, []);
    });

    test(`${name}, ${colorScheme}: a signed-out person signs in first, and the link is spent after that`, async (t) => {
      const page = await open(t, { ...ACCOUNT, signedIn: false, card: CARD });
      await page.getByRole('button', { name: 'Sign in' }).click();
      const user = page.locator('#login-username');
      await user.waitFor();
      await shot(page, 'sign-in');
      assert.ok(!routes().includes('/handover/open'));
      assert.ok(!page.url().includes('#'));
      await user.fill('someone');
      await page.locator('#login-password').fill('any words');
      await page.locator('#login-submit').click();
      await page.getByText('Cat or dog?').waitFor();
      assert.equal(routes().filter((route) => route === '/handover/open').length, 1);
      assert.equal(await page.evaluate(() => sessionStorage.getItem('webagent.handover.link')), null);
    });

    test(`${name}, ${colorScheme}: a refused link says why and offers nothing`, async (t) => {
      const page = await open(t, { status: 410, shown: { error: 'This link was already used. Ask your assistant for a new one.', code: 'link_used' } });
      await page.getByText('This link was already used').waitFor();
      await shot(page, 'refused');
      assert.equal(await page.getByRole('button').count(), 0);
    });
  }

  const visit = async (t, change, prepare = () => {}) => {
    reset(change);
    const context = await browser.newContext({ viewport });
    t.after(() => context.close());
    const page = await context.newPage();
    await page.addInitScript(() => { window.close = () => { window.closes = (window.closes || 0) + 1; }; });
    await prepare(page);
    await page.goto(`${origin}/handover#wahl_secret`);
    return page;
  };

  test(`${name}: a page that has ended closes the chat and forgets its credential`, async (t) => {
    const page = await visit(t);
    await page.locator('.chat-action-credential input').waitFor();
    state.over = true;
    // The page asks again when it is looked at, and at once hears that it has ended.
    await page.evaluate(() => document.dispatchEvent(new Event('visibilitychange')));
    await page.getByText('This page has ended').waitFor();
    assert.equal(await page.evaluate(() => sessionStorage.getItem('webagent.handover')), null);
    assert.equal(await page.locator('.chat-action-credential').count(), 0);
    await page.reload();
    await page.getByText('This link is not valid').waitFor();
  });

  // The page's own code, then a file of the whole chat.
  for (const [missing, press] of [['**/web/chat/session/outside-chat.js', ''], ['**/web/chat/chat.html*', 'Open the full chat']]) {
    test(`${name}: a file that cannot be loaded (${missing}) is said and tried again without the link`, async (t) => {
      const page = await visit(t, {}, (fresh) => fresh.route(missing, (route) => route.abort()));
      if (press) await page.getByRole('button', { name: press }).click();
      const again = page.getByRole('button', { name: 'Try again' });
      await again.waitFor();
      await page.getByRole('heading', { name: 'The page could not be loaded' }).waitFor();
      await page.unroute(missing);
      await again.click();
      await page.locator('.chat-action-credential input').waitFor();
      assert.equal(routes().filter((route) => route === '/handover/visit').length, 1);
    });
  }

  test(`${name}: an account's page that cannot be loaded is tried again, and the link is spent once`, async (t) => {
    const missing = '**/web/chat/panels/panels.js';
    const page = await visit(t, { ...ACCOUNT, card: CARD }, (fresh) => fresh.route(missing, (route) => route.abort()));
    await page.getByRole('heading', { name: 'The page could not be loaded' }).waitFor();
    await page.unroute(missing);
    await page.getByRole('button', { name: 'Try again' }).click();
    await page.getByText('Cat or dog?').waitFor();
    assert.equal(routes().filter((route) => route === '/handover/open').length, 1);
  });

  test(`${name}: a page that ends while the chat's files load says so and shows no chat`, async (t) => {
    const page = await visit(t);
    let go;
    const held = new Promise((resolve) => { go = resolve; });
    await page.route('**/web/chat/chat.css*', async (route) => { await held; await route.continue(); });
    await page.getByRole('button', { name: 'Open the full chat' }).click();
    state.over = true;
    await page.evaluate(() => document.dispatchEvent(new Event('visibilitychange')));
    await page.getByText('This page has ended').waitFor();
    const arrived = page.waitForResponse('**/web/chat/chat.css*');
    go();
    await arrived;
    await page.waitForTimeout(500);
    assert.equal(await page.getByText('This page has ended').isVisible(), true);
    assert.equal(await page.locator('.handover-chat').isVisible(), false);
  });

  test(`${name}: nothing waiting, and a chat of another account`, async (t) => {
    let page = await visit(t, ACCOUNT);
    await page.getByRole('heading', { name: 'Nothing is waiting for you' }).waitFor();
    await page.getByText('You can go back to your assistant.').waitFor();
    page = await visit(t, { ...ACCOUNT, elsewhere: true });
    await page.getByText('It was deleted or belongs to another account.').waitFor();
  });

  test(`${name}: text typed but not sent is not kept in the browser`, async (t) => {
    const page = await visit(t);
    await page.getByRole('button', { name: 'Open the full chat' }).click();
    await page.locator('.composer-input').waitFor({ state: 'attached' });
    // The credential card covers the composer.
    await page.locator('.composer-input').evaluate((field) => {
      field.value = 'not sent';
      field.dispatchEvent(new Event('input', { bubbles: true }));
    });
    assert.equal(await page.evaluate(() => JSON.stringify(localStorage).includes('not sent')), false);
  });

  test(`${name}: a proven app is named by its address; without a link nothing is asked`, async (t) => {
    let page = await visit(t, { shown: { ...VISITOR, outside_checked: true } });
    await page.getByRole('heading', { name: 'claude.ai needs you' }).waitFor();
    assert.equal(await page.getByText('We could not verify this app.').count(), 0);
    assert.match(await page.locator('.chat-action-warning').innerText(), /visitor connection of claude\.ai, not to an account of yours/);
    reset();
    page = await (await page.context().browser().newContext({ viewport })).newPage();
    t.after(() => page.context().close());
    await page.goto(`${origin}/handover`);
    await page.getByText('This link is not valid').waitFor();
    assert.deepEqual(state.calls, []);
  });

  const answer = async (page) => {
    await page.getByText('Dog', { exact: true }).click();
    await page.getByRole('button', { name: 'Submit' }).click();
    await page.getByRole('heading', { name: 'All done' }).waitFor();
  };
  const closes = (page) => page.evaluate(() => window.closes || 0);

  test(`${name}: the tab counts down and closes itself; where the browser refuses, the page says so`, async (t) => {
    const page = await visit(t, { ...ACCOUNT, checked: true, followed: true, card: CARD });
    await answer(page);
    await page.getByText('claude.ai goes on by itself.').waitFor();
    for (const left of ['3', '2', '1']) await page.getByText('Closing in ' + left).waitFor();
    await page.getByText('You can close this tab.').waitFor();
    assert.equal(await closes(page), 1);
    // The next look at the server starts no second countdown.
    await page.waitForTimeout(4500);
    assert.equal(await closes(page), 1);
    assert.equal(await page.getByText('Closing in').count(), 0);
  });

  test(`${name}: the countdown stops on a press, and for something new`, async (t) => {
    const page = await visit(t, { ...ACCOUNT, card: CARD });
    await answer(page);
    state.approval = APPROVAL;
    await page.getByRole('button', { name: 'Approve' }).waitFor();
    assert.equal(await page.getByText('Closing in').count(), 0);
    await page.getByRole('button', { name: 'Approve' }).click();
    const stay = page.getByRole('button', { name: 'Keep this page open' });
    await stay.waitFor();
    assert.ok((await stay.boundingBox()).height >= 44);
    await stay.click();
    await page.getByText('You can close this tab.').waitFor();
    await page.waitForTimeout(4500);
    assert.equal(await closes(page), 0);
  });

  test(`${name}: a link loaded unseen is not used up before somebody looks`, async (t) => {
    const page = await visit(t, {}, (fresh) => fresh.addInitScript(() => {
      window.unseen = true;
      Object.defineProperty(document, 'hidden', { get: () => window.unseen });
    }));
    await page.waitForTimeout(500);
    assert.deepEqual(routes(), ['/handover/inspect']);
    await page.evaluate(() => { window.unseen = false; document.dispatchEvent(new Event('visibilitychange')); });
    await page.locator('.chat-action-credential input').waitFor();
  });
}
