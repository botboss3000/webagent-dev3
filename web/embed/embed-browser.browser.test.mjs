// Browser fixture: the browser of a signed-in person in the chat on a website, with a stand-in for the browser's worker.
// A client website on one origin loads the shipped loader and the framed chat from the app's origin. Checks who gets it,
// that nothing is loaded for others or before it is needed, that every request carries the chat's own sign-in and no
// address does, a renewed sign-in, a change of person, the small window, and what the website's page hears.
import test from 'node:test';
import assert from 'node:assert/strict';
import { createServer } from 'node:http';
import { CONFIG, start, withChat } from '../chat/sharing/__fixtures__/shared-chat.mjs';

// One tab for each address the agent opens. It asks for the engine and one page as the real one does, with the sign-in it was given.
const FAKE = `const post = (type, data = {}) => self.postMessage({ type, ...data });
let tabs = []; let active = 0; let token = ''; let website = false; const waiting = [];
const row = () => tabs.map((tab) => ({ ...tab, active: tab.id === active }));
const tell = () => { post('tabs', { tabs: row() }); post('state', { state: { url: tabs.find((tab) => tab.id === active)?.url || 'about:blank', title: '', back: false, forward: false, loading: false, tabs: row() } }); };
const get = (path) => fetch('/api/v3/browser/page/' + path, { method: path.startsWith('engine') ? 'GET' : 'POST', headers: website ? { authorization: 'Bearer ' + token } : {} }).catch(() => ({ status: 0 }));
const ask = async (path) => { let got = await get(path); if (got.status === 401) { post('token', { used: token }); token = await new Promise((done) => waiting.push(done)); got = await get(path); } return got.status; };
self.onmessage = async ({ data }) => {
  if (data.type === 'start') { ({ token, website } = data); await ask('engine/tinybrowser.core.wasm');
    const paper = data.canvas.getContext('2d'); paper.fillStyle = '#dde'; paper.fillRect(0, 0, 9999, 9999);
    tabs = data.tabs; active = tabs.find((tab) => tab.active)?.id || 0; post('ready'); tell(); return; }
  if (data.type === 'token') { waiting.shift()?.(data.token); return; }
  if (data.type === 'input') return;
  const { id, name, args } = data;
  if (name === 'agent' && args.call.args.action === 'click' && !args.yes) { post('done', { id, value: { ask: { title: 'Send the form?', text: 'On shop.example', yes: 'Send', no: 'Do not send', mark: 'm' } } }); return; }
  if (name === 'agent' || name === 'visit' || name === 'open') { const url = args.call?.args.url ?? args.url; const status = await ask('hop');
    if (url) { active = tabs.length + 1; tabs = [...tabs, { id: active, chat: args.call?.session ?? '', mine: false, used: Date.now(), run: { id: args.call?.run ?? '', at: Date.now() }, seen: [url], url, title: 'Secret title', ok: true }]; tell(); }
    post('done', { id, value: args.call ? { output: { url, tab: active, status } } : { ok: true } }); return; }
  if (name === 'tab') { active = args.id; tell(); }
  if (name === 'pick') { post('done', { id, value: { chat: 's1', box: { x: 20, y: 20, width: 80, height: 20 }, element: { tag: 'button', text: 'Buy', url: 'https://www.shop.example/a', tab: active, ref: 1 } } }); return; }
  if (name === 'picked') { post('done', { id, value: { x: 20, y: 20, width: 80, height: 20 } }); return; }
  post('done', { id, value: name === 'save' ? { storage: {}, asChrome: [] } : { ok: true } });
};`;

const plain = { left: [], center: [], right: [] };
const ROW = { left: ['chat-options'], center: ['input'], right: ['send'] };
const FOOTER = { ...CONFIG['chat-footer'], controls: { ...CONFIG['chat-footer'].controls, 'chat-options': { icon: 'plus', items: ['attach', 'browser'] } }, idle: { rows: { 1: ROW } }, primary: { rows: { 1: ROW } } };
const descriptor = (size) => ({ agent: { id: 'a', name: 'Fixture' }, config: {}, visitors: true, welcome: null, guest_notice: null,
  widget: { layout: size.layout || 'floating', window: { width: size.w || 440, width_unit: 'px', height: size.h || 620, height_unit: 'px', min_width: 300, min_height: 320, resizable: true, movable: true },
    launcher: { mode: 'button', shape: 'circle', position: 'right', icon: 'bot', accent: '#4f46e5', label: 'Chat', aria_label: 'Open chat', draggable: false } },
  web_chat: { 'chat-shell.json': { ...CONFIG['chat-shell'], chat_is: 'embed', narrow_follows_mobile: false }, 'chat-header.json': { ...CONFIG['chat-header'], rows: [{ ...plain, left: size.grip ? ['window-grip'] : [], right: ['session-title', 'window-minimize', 'window-close'] }, plain, plain] }, 'chat-footer.json': FOOTER, 'chat-messages.json': CONFIG['chat-messages'] } });

const RUN = { id: 'r1', status: 'running', created_at: 1 };
const ROWS = start().messages.map((message) => ({ ...message, run_id: 'r1' }));

/** Runs `body` on a client website whose returning visitor is `who`: { user, guest, browser }. */
async function onWebsite({ width = 1280, size = {}, who = { user: 'gus', guest: false, browser: true }, storage = true, miss = '' }, body) {
  let site = null;
  const asked = []; // every request of the browser: { path, address, bearer, agent, body }
  const work = { waiting: [], results: [] };
  // Every sign-in given out stays good, as on the server, until a test takes them back by setting `good`.
  const given = new Set();
  const signs = { made: 0, newest: '', get good() { return this.newest; }, set good(value) { given.clear(); this.newest = value; }, who, refuse: false };
  const loaded = [];
  const api = ({ method, at, url }) => {
    if (at.endsWith('/descriptor')) return [200, descriptor(size)];
    if (at.endsWith('/access-mode')) return [200, { guest_access: true }];
    if (at.endsWith('/resume')) {
      if (signs.down) return [503, { error: 'Later' }];
      if (signs.refuse) return [401, { error: 'Authentication required' }];
      given.add(signs.newest = `sign-in-${++signs.made}`);
      return [200, { token: signs.good, resume_token: 'returning', expires_at: Date.now() / 1000 + 3600, browser: signs.who.browser, user: { user_id: signs.who.user, is_guest: signs.who.guest } }];
    }
    if (at.endsWith('/main-chat/open')) return [200, {}];
    if (at === '/sessions' && method === 'GET') return [200, { sessions: [{ id: 's1', agent_id: 'a', title: 'Order 1042' }] }];
    if (at === '/sessions/s1' && url.searchParams.get('view') === 'summary') return [200, { session: { id: 's1', agent_id: 'a', title: 'Order 1042' } }];
    return null;
  };
  await withChat({ phone: width < 800, width, api, state: { user: who.user, messages: ROWS, runs: [RUN] },
    open: async ({ page, context, base }) => {
      const app = base.replace('127.0.0.1', 'localhost');
      site = createServer((request, response) => {
        response.writeHead(200, { 'content-type': 'text/html; charset=utf-8' });
        response.end(`<!doctype html><meta name="viewport" content="width=device-width,initial-scale=1"><title>Client</title>
          <script>window.heard = []; addEventListener('message', (event) => heard.push(JSON.stringify(event.data)));</script>
          <h1>Shop</h1><p>${'Words. '.repeat(200)}</p><script src="${app}/web/embed/loader.js" data-agent="a" data-theme="light"></script>`);
      });
      await new Promise((resolve) => site.listen(0, '127.0.0.1', resolve));
      await context.addInitScript((keeps) => {
        if (!location.pathname.startsWith('/embed/')) return;
        localStorage.setItem('webagent.widget.resume:a', 'returning');
        if (!keeps) Object.defineProperty(window, 'indexedDB', { get() { throw new DOMException('no', 'SecurityError'); } });
      }, storage);
      // The browser drops what it is loading when the computer's network changes, as it does while other tests start or end.
      page.on('requestfailed', (request) => { if (request.failure()?.errorText === 'net::ERR_NETWORK_CHANGED') signs.cut = true; });
      page.on('request', (request) => loaded.push(new URL(request.url()).pathname));
      await context.route('**/web/pages/agent/browser/worker.js', (route) => route.fulfill({ contentType: 'text/javascript', body: FAKE }));
      if (miss) await context.route('**/' + miss + '*', (route) => { const gone = miss; miss = ''; return gone ? route.abort('connectionreset') : route.continue(); });
      await context.route('**/embed/a/resume', async (route) => { signs.renewing = true; if (signs.slow) await new Promise((done) => { setTimeout(done, signs.slow); }); await route.continue(); });
      await context.route('**/api/v3/sessions/s1/**', (route) => {
        const old = signs.refuseOnce && !signs.seen && route.request().method() !== 'OPTIONS';
        if (!old) return route.continue();
        signs.seen = true;
        return route.fulfill({ status: 401, contentType: 'application/json', body: '{"error":"Authentication required"}' });
      });
      await context.route('**/api/v3/browser/page/**', async (route) => {
        const request = route.request();
        const headers = await request.allHeaders();
        const path = new URL(request.url()).pathname.split('/page/')[1];
        const bearer = (headers.authorization || '').replace('Bearer ', '');
        const sent = path.startsWith('engine') || path === 'hop' ? null : request.postDataJSON();
        asked.push({ path, address: request.url(), bearer, agent: headers['x-browser-agent'], cookie: headers.cookie, body: sent });
        if (signs.drop === path) { signs.drop = ''; return route.abort('connectionreset').catch(() => {}); }
        const json = (value, status = 200) => route.fulfill({ status, contentType: 'application/json', body: JSON.stringify(value) }).catch(() => {});
        if (!given.has(bearer)) return json({ error: 'Authentication required' }, 401);
        if (path === 'rules') return json({ unrestricted: true, sites: [], blocked: [] });
        if (path === 'work/result') work.results.push(sent);
        if (path !== 'work') return json({});
        await new Promise((done) => { setTimeout(done, 80); });
        return json({ call: work.waiting.shift() ?? null });
      });
      await page.goto(`http://127.0.0.1:${site.address().port}/`);
    } }, async (tools) => {
    const { page, press } = tools;
    const frame = page.frameLocator('iframe');
    // The whole framed chat loads first: slow on a busy computer, and loaded again when its files were dropped.
    const first = frame.locator('#chat-panel[data-session="s1"] .bubble-row').first();
    for (const end = Date.now() + 60000; ;) {
      try { await first.waitFor({ state: 'attached', timeout: 2000 }); break; } catch (error) { if (Date.now() > end) throw error; }
      if (signs.cut) { signs.cut = false; asked.length = loaded.length = 0; await page.reload(); }
    }
    const launch = async () => { await press(page.locator('.wa-launcher-main')); await frame.locator('.composer-input').waitFor(); };
    const options = () => press(frame.getByRole('button', { name: 'Chat options' }));
    const until = async (what, why) => { for (let i = 0; i < 160 && !what(); i++) await page.waitForTimeout(50); assert.ok(what(), why); };
    const call = async (id, args) => { const before = work.results.length; work.waiting.push({ id, session: 's1', args, sites: [], blocked: [] }); await until(() => work.results.length > before, `a result for ${id}`); return work.results.at(-1); };
    const shot = async (label) => { if (process.env.SHOTS) { await page.waitForTimeout(400); await page.screenshot({ path: `${process.env.SHOTS}/widget-browser-${label}-${width}.png` }); } };
    try {
      await body({ ...tools, frame, launch, options, until, call, shot, asked, work, signs, loaded, card: frame.locator('.chat-browser-card'), stage: frame.locator('.chat-browser-stage') });
      // Whatever happened: the sign-in was in no address, no cookie went along, and every request named the chat's agent.
      for (const { address, cookie, agent, path } of asked) {
        assert.doesNotMatch(address, /sign-in-/, 'no sign-in in an address');
        assert.equal(cookie, undefined, 'no cookie');
        if (/^(rules|work)/.test(path)) assert.equal(agent, 'a');
      }
      // The website's page hears nothing of what the browser shows.
      const heard = await page.evaluate(() => window.heard.join('\n'));
      assert.doesNotMatch(heard, /shop\.example|Secret title|data:image|sign-in-/);
    } finally { site?.closeAllConnections(); await new Promise((resolve) => site.close(resolve)); }
  });
}

const SHOP = { action: 'open', url: 'https://www.shop.example/a' };
const started = (loaded) => loaded.some((file) => /browser\/worker\.js$/.test(file));

for (const width of [360, 1280]) {
  test(`${width}px: a signed-in person has the browser in the website's chat`, async () => {
    await onWebsite({ width }, async ({ frame, page, launch, options, call, shot, press, asked, loaded, signs, card, stage, until }) => {
      await until(() => asked.some((item) => item.path === 'work'), 'it waits for the agent');
      assert.equal(asked.find((item) => item.path === 'work').body.visible, false, 'a closed window is not in sight');
      await launch();
      await until(() => asked.at(-1).path === 'work' && asked.at(-1).body.visible === true, 'the open one is');
      assert.deepEqual(asked.at(-1).body.chats, ['s1']);
      assert.equal(started(loaded), false, 'the browser is not started before it is needed');
      assert.equal((await call('c1', SHOP)).output.status, 200);
      await card.getByText('shop.example').waitFor();
      await shot('card');
      await press(card);
      await stage.locator('.agent-browser canvas').waitFor();
      assert.equal(await stage.getByLabel('Open the Browser page').count(), 0, 'there is no Browser page here');
      const room = async () => stage.evaluate((node) => { const box = (item) => item.getBoundingClientRect(); const [all, chat, canvas, composer] = [node, node.parentElement, node.querySelector('canvas'), document.querySelector('#composer')].map(box); return { wide: Math.abs(all.width - chat.width), gap: Math.abs(all.bottom - composer.top), canvas: canvas.height }; });
      const at = await room();
      assert.ok(at.wide <= 2 && at.gap <= 1 && at.canvas > 200, JSON.stringify(at));
      await shot('open');

      // The sign-in runs out: the page and the worker both get the next one and nothing is lost.
      signs.good = 'gone';
      const before = signs.made;
      assert.equal((await call('c2', { action: 'open', url: 'https://www.shop.example/b' })).output.status, 200);
      assert.ok(signs.made > before);
      assert.equal(asked.at(-1).bearer, signs.good);

      // Pointing: the message box stands at the lower edge in place of the chat's own, also while a menu makes the frame grow.
      await press(stage.getByLabel('Point at something'));
      await stage.locator('.agent-browser-pointing').waitFor();
      await stage.locator('.agent-browser-pointing')[width < 800 ? 'tap' : 'click']({ position: { x: 40, y: 30 } });
      const box = stage.locator('.agent-browser-comment.is-shown');
      await box.locator('.composer-input').waitFor();
      assert.equal(await frame.locator('#chat-panel > .chat-surface > #composer').evaluate((node) => getComputedStyle(node).visibility), 'hidden', 'one message box');
      await shot('point');
      await box.locator('.composer-input').fill('What does this cost?');
      await press(box.locator('.composer-btn-send'));
      await box.waitFor({ state: 'detached' });

      // The Chat options row: the tabs of this chat, and one opens over the conversation.
      await press(stage.getByLabel('Close the browser'));
      await stage.waitFor({ state: 'detached' });
      await options();
      const row = frame.locator('.chat-options-row', { hasText: 'Browser' });
      assert.match(await row.innerText(), /2 tabs/);
      await press(row);
      await shot('row');
      await press(frame.locator('.chat-browser-tab').nth(1));
      await stage.waitFor();
      await page.waitForTimeout(300);
      await press(stage.getByLabel('Close the browser'));

      // The agent's link opens the page here, not in a window of the app.
      await frame.locator('#chat-messages-inner').evaluate((list) => { const link = Object.assign(document.createElement('a'), { textContent: 'the page', href: '/agent/a/browser?pageChat=s1&pageTab=9&page=https%3A%2F%2Fwww.shop.example%2Fc', target: '_blank' }); list.querySelector('.bubble-row').append(link); });
      await press(frame.getByText('the page', { exact: true }));
      await stage.waitFor();
      await frame.locator('.chat-browser-stage input[aria-label="Address"]').waitFor();
      await page.waitForFunction(() => true);
      assert.equal(page.context().pages().length, 1, 'no new window');
      assert.match(page.url(), /127\.0\.0\.1/);
    });
  });
}

test('visitors without it have nothing of it, and nothing of it is loaded for them', async () => {
  await onWebsite({ who: { user: 'gus', guest: true, browser: false } }, async ({ page, frame, launch, options, asked, loaded, card }) => {
    await launch();
    await page.waitForTimeout(700);
    assert.equal(asked.length, 0);
    assert.equal(loaded.some((file) => /\/browser\/(agent-link|page|view|client|card|worker)\.js$/.test(file)), false);
    assert.equal(await card.count(), 0);
    await options();
    await frame.locator('.chat-options-row').first().waitFor();
    assert.equal(await frame.locator('.chat-options-row', { hasText: 'Browser' }).count(), 0);
  });
});

const keptHere = (frame) => frame.locator('body').evaluate(() => new Promise((done) => {
  const open = indexedDB.open('agent-browser', 1);
  open.onupgradeneeded = () => { open.result.createObjectStore('keys'); open.result.createObjectStore('browsers'); };
  open.onsuccess = () => { const all = open.result.transaction('browsers').objectStore('browsers').getAllKeys(); all.onsuccess = () => { open.result.close(); done(all.result); }; };
}));

test('a visitor whose agent has it browses too, and nothing of theirs stays for whoever comes next', async () => {
  await onWebsite({ who: { user: 'v1', guest: true, browser: true } }, async ({ page, frame, launch, call, asked, card, until, signs }) => {
    await launch();
    await call('c1', SHOP);
    await card.waitFor();
    assert.ok(asked.some(({ path }) => path === 'hop'));
    await page.waitForTimeout(300);
    const own = await keptHere(frame);
    assert.ok(own.length && own.every((key) => key.startsWith('["visitor:v1"')), own.join(' '));
    // An account in the same chat window, also one made out of the visitor's own.
    signs.who = { user: 'v1', guest: false, browser: true };
    await page.reload();
    const before = asked.length;
    await until(() => asked.slice(before).some(({ path }) => path === 'work'), 'the next one is here');
    const left = async () => (await keptHere(frame)).filter((key) => key.includes('visitor:'));
    for (let i = 0; i < 20 && (await left()).length; i++) await page.waitForTimeout(250);
    assert.deepEqual(await left(), []);
  });
});

test('a visitor who cannot come back leaves nothing', async () => {
  await onWebsite({ who: { user: 'v1', guest: true, browser: true } }, async ({ page, frame, launch, call, signs }) => {
    await launch();
    await call('c1', SHOP);
    await page.waitForTimeout(300);
    assert.ok((await keptHere(frame)).length);
    signs.refuse = true;
    signs.good = 'none';
    for (let i = 0; i < 40 && (await keptHere(frame)).length; i++) await page.waitForTimeout(250);
    assert.deepEqual(await keptHere(frame), []);
  });
});

test('another person in the same chat window finds nothing of the last one', async () => {
  await onWebsite({}, async ({ page, launch, call, press, asked, signs, card, stage, until, work }) => {
    await launch();
    await call('c1', SHOP);
    await press(card);
    await stage.locator('canvas').waitFor();
    // The sign-in ends and the website's guest takes over in the same window.
    signs.who = { user: 'visitor', guest: true, browser: false };
    signs.good = 'gone';
    await stage.waitFor({ state: 'detached' });
    assert.equal(await card.count(), 0);
    await page.waitForTimeout(400);
    const quiet = asked.length;
    work.waiting.push({ id: 'c9', session: 's1', args: SHOP, sites: [], blocked: [] });
    await page.waitForTimeout(700);
    assert.equal(asked.length, quiet, 'nothing is asked in the visitor’s name');
    await until(() => page.workers().length === 0, 'the browser was stopped');
  });
});

test('a call that waits behind another does not start the last person’s browser again', async () => {
  await onWebsite({}, async ({ page, launch, call, asked, signs, card, until, work }) => {
    await launch();
    await call('c1', SHOP);
    // The first asks the person; the second waits behind it.
    work.waiting.push({ id: 'q1', session: 's1', args: { action: 'click', ref: 1 }, sites: [], blocked: [] }, { id: 'q2', session: 's1', args: SHOP, sites: [], blocked: [] });
    await until(() => asked.filter((item) => item.path === 'work/ack').length === 3, 'both were taken');
    signs.who = { user: 'eve', guest: false, browser: true };
    signs.good = 'gone';
    await until(() => page.workers().length === 0, 'the browser was stopped');
    const hops = asked.filter((item) => item.path === 'hop').length;
    await page.waitForTimeout(1500);
    assert.equal(page.workers().length, 0, 'and stays so');
    assert.equal(asked.filter((item) => item.path === 'hop').length, hops);
    assert.deepEqual(work.results.map(({ id }) => id), ['c1']);
    assert.equal(await card.count(), 0);
    // The new person has a browser of their own.
    assert.equal((await call('e1', SHOP)).output.tab, 1);
  });
});

test('the chat stays connected when the browser is the one that renews its sign-in', async () => {
  await onWebsite({}, async ({ page, frame, launch, call, signs, until, press, calls }) => {
    await launch();
    await call('c1', SHOP);
    signs.slow = 600;
    const before = signs.made;
    signs.good = 'gone';
    signs.renewing = false;
    await until(() => signs.renewing, 'the browser renews');
    // The chat asks at that moment, with the old sign-in.
    signs.refuseOnce = true;
    await frame.locator('.composer-input').fill('Hello');
    await press(frame.locator('#chat-panel > .chat-surface > #composer .composer-btn-send'));
    await until(() => calls.some((item) => item.method === 'POST' && item.path === '/sessions/s1/messages'), 'the message went');
    await page.waitForTimeout(300);
    assert.equal(signs.made, before + 1, 'one renewal for both');
    assert.equal(await page.evaluate(() => window.heard.some((text) => text.includes('"connected":false'))), false);
    assert.equal((await call('c2', SHOP)).output.tab, 2, 'the same browser goes on');
  });
});

test('a file of the browser that did not arrive is asked for again', async () => {
  await onWebsite({ miss: 'agent-link.js' }, async ({ launch, call }) => {
    await launch();
    assert.equal((await call('c1', SHOP)).output.status, 200);
  });
});

test('signed out for good, the browser closes', async () => {
  await onWebsite({}, async ({ page, launch, call, press, signs, card, stage, until }) => {
    await launch();
    await call('c1', SHOP);
    await press(card);
    await stage.locator('canvas').waitFor();
    signs.refuse = true;
    signs.good = 'gone';
    await stage.waitFor({ state: 'detached' });
    assert.equal(await card.count(), 0);
    await until(() => page.workers().length === 0, 'the browser was stopped');
  });
});

test('a question behind the closed window is told without saying what or where', async () => {
  await onWebsite({}, async ({ page, frame, launch, work, press, until }) => {
    await launch();
    await press(frame.getByRole('button', { name: /^Close/ }));
    await page.waitForTimeout(200);
    work.waiting.push({ id: 'q1', session: 's1', args: { action: 'click', ref: 1 }, sites: [], blocked: [] });
    await page.waitForFunction(() => window.heard.some((text) => text.includes('The agent asks you something')));
    await launch();
    await press(frame.getByRole('button', { name: 'Send', exact: true }).last());
    await until(() => work.results.length === 1, 'the answer reached the agent');
  });
});

test('without storage it works and says what is lost', async () => {
  await onWebsite({ storage: false }, async ({ launch, call, press, card, stage, frame }) => {
    await launch();
    await call('c1', SHOP);
    await press(card);
    await stage.getByText('This browser keeps nothing for this chat').waitFor();
    await press(stage.getByLabel('Close the browser'));
    await frame.locator('.chat-browser-card').getByText('shop.example').waitFor();
  });
});

test('a connection that drops at any step loses one call at most', async () => {
  await onWebsite({}, async ({ page, launch, call, signs, work, until, press, card, stage }) => {
    await launch();
    // While it starts: the rules cannot be read, which the agent is told; the next call starts it.
    signs.drop = 'rules';
    await call('c0', SHOP);
    for (const [step, path] of ['work', 'hop', 'work/result', 'work/ack'].entries()) {
      signs.drop = path;
      const before = work.results.length;
      work.waiting.push({ id: `d${step}`, session: 's1', args: { ...SHOP, url: `https://www.shop.example/${step}` }, sites: [], blocked: [] });
      await until(() => signs.drop === '', `${path} was dropped`);
      await page.waitForTimeout(500);
      const after = await call(`e${step}`, { ...SHOP, url: `https://www.shop.example/again-${step}` });
      assert.equal(after.output?.status, 200, `${path}: ${JSON.stringify(after)}`);
      assert.ok(work.results.length > before);
    }
    // The sign-in runs out while the way to a new one is down: the browser waits and goes on.
    signs.down = true;
    signs.good = 'gone';
    await page.waitForTimeout(1500);
    signs.down = false;
    assert.equal((await call('f1', SHOP)).output.status, 200);
    await press(card);
    await stage.locator('canvas').waitFor();
  });
});

test('a refused message from Point keeps its words, and a file stays in the box it was given to', async () => {
  await onWebsite({}, async ({ page, frame, launch, call, press, card, stage, fail, calls }) => {
    await launch();
    await call('c1', SHOP);
    await press(card);
    await stage.locator('.agent-browser[data-ready]').waitFor();
    await press(stage.getByLabel('Point at something'));
    await stage.locator('.agent-browser-pointing').click({ position: { x: 40, y: 30 } });
    const box = stage.locator('.agent-browser-comment.is-shown');
    const words = box.locator('.composer-input');
    await words.fill('What does this cost?');
    fail['POST /sessions/s1/messages'] = [409, { error: 'Not now' }];
    await press(box.locator('.composer-btn-send'));
    await box.getByText('Message not sent').waitFor();
    assert.equal(await words.inputValue(), 'What does this cost?');
    const paste = (target) => target.evaluate((input) => { const data = new DataTransfer(); data.items.add(new File(['x'], 'note.txt', { type: 'text/plain' })); input.dispatchEvent(new ClipboardEvent('paste', { clipboardData: data, bubbles: true, cancelable: true })); });
    const outer = frame.locator('#chat-panel > .chat-surface > #composer');
    await paste(words);
    await box.getByLabel('Remove note.txt').waitFor();
    assert.equal(await outer.getByLabel('Remove note.txt').count(), 0, 'not in the chat’s own box');
    await box.locator('.composer-btn-send').click();
    await box.waitFor({ state: 'detached' });
    const sent = calls.filter((item) => item.method === 'POST' && item.path === '/sessions/s1/messages');
    assert.equal(sent.length, 2);
    assert.match(JSON.stringify(sent[1].body), /What does this cost\?[^]*shop\.example/);
    await press(stage.getByLabel('Close the browser'));
    await paste(outer.locator('.composer-input'));
    await outer.getByLabel('Remove note.txt').waitFor();
    assert.equal(await page.evaluate(() => window.heard.some((text) => /What does this cost|note\.txt/.test(text))), false);
  });
});

test('two windows of the same person each have their own tabs, and a call is done once', async () => {
  await onWebsite({}, async ({ page, launch, call, asked, work, until }) => {
    await launch();
    await call('c1', SHOP);
    const other = await page.context().newPage();
    await other.goto(page.url());
    const windows = () => new Set(asked.filter((item) => item.path === 'work').slice(-12).map((item) => item.body.page));
    await until(() => windows().size === 2, 'both wait for work');
    for (const id of ['c2', 'c3', 'c4']) assert.equal((await call(id, { ...SHOP, url: `https://www.shop.example/${id}` })).output.status, 200);
    assert.deepEqual(work.results.map(({ id }) => id), ['c1', 'c2', 'c3', 'c4']);
    await other.close();
    await page.waitForTimeout(300); // what it had asked for has run out
    assert.equal((await call('c5', SHOP)).output.status, 200, 'the one that is left goes on');
  });
});

test('where the website moves the window, the buttons of the browser over it can be pressed', async () => {
  await onWebsite({ size: { w: 340, h: 320, grip: true } }, async ({ page, launch, call, press, card, stage, until }) => {
    await launch();
    await call('c1', SHOP);
    const zones = page.locator('.wa-chat-drag-zone');
    await zones.first().waitFor({ state: 'attached' });
    await press(card);
    await stage.locator('.agent-browser[data-ready]').waitFor();
    await zones.first().waitFor({ state: 'detached' });
    const back = await stage.getByLabel('Back', { exact: true }).boundingBox();
    const hit = await page.evaluate(({ x, y }) => { let at = document.elementFromPoint(x, y); while (at?.shadowRoot) at = at.shadowRoot.elementFromPoint(x, y); return at.tagName; }, { x: back.x + back.width / 2, y: back.y + back.height / 2 });
    assert.equal(hit, 'IFRAME');
    await press(stage.getByLabel('Close the browser'));
    await zones.first().waitFor({ state: 'attached' });
    // Dragging there moves the window again.
    const frame = page.locator('iframe');
    const [before, zone] = [await frame.boundingBox(), await zones.first().boundingBox()];
    await page.mouse.move(zone.x + 10, zone.y + 10);
    await page.mouse.down();
    await page.mouse.move(zone.x - 90, zone.y - 60, { steps: 5 });
    await page.mouse.up();
    assert.ok((await frame.boundingBox()).x < before.x - 50, 'the window moved');
  });
});

for (const [label, size] of [['smallest', { w: 300, h: 320 }], ['panel', { layout: 'panel' }]]) {
  test(`${label} window: the website keeps room`, async () => {
    await onWebsite({ size }, async ({ launch, call, press, card, stage, frame, shot }) => {
      await launch();
      await call('c1', SHOP);
      await press(card);
      await stage.locator('canvas').waitFor();
      await stage.locator('.agent-browser[data-ready]').waitFor();
      await shot(label);
      const got = await stage.evaluate((node) => { const box = (item) => item.getBoundingClientRect(); const close = node.querySelector('[aria-label="Close the browser"]'); const at = box(close); return { canvas: box(node.querySelector('canvas')).height, reach: close.contains(document.elementFromPoint(at.x + at.width / 2, at.y + at.height / 2)), address: box(node.querySelector('[aria-label="Address"]')).width, plus: box(node.querySelector('[aria-label="New tab"]')).right <= at.left + 1 || box(node.querySelector('[aria-label="New tab"]')).top >= at.bottom - 1, all: innerHeight }; });
      assert.ok(got.reach && got.plus && got.address >= 50 && got.canvas >= (label === 'smallest' ? 110 : 300), JSON.stringify(got));
      await press(stage.getByLabel('Close the browser'));
      await stage.waitFor({ state: 'detached' });
      assert.equal(await frame.locator('#composer').first().isVisible(), true);
    });
  });
}
