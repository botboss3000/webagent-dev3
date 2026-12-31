// Browser fixture: the website chat widget as a side panel and in a box of the page (docs/chat-widget.md, "Side panel", "In the page"). A client website on one
// origin loads the real loader, window and framed chat from the app's origin, so the page, the frame and the bridge between
// them are the shipped ones; only the app's API is stubbed.
import test from 'node:test';
import assert from 'node:assert/strict';
import { createServer } from 'node:http';
import { readFile } from 'node:fs/promises';
import { fileURLToPath } from 'node:url';
import path from 'node:path';

const ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..', '..');
const TYPES = { '.html': 'text/html; charset=utf-8', '.css': 'text/css', '.js': 'text/javascript; charset=utf-8', '.json': 'application/json', '.svg': 'image/svg+xml' };
// The shipped chat-widget.json, chat-header.json and chat-shell.json values these tests rest on: the check runs without config/.
const WIDGET = { layout: 'floating',
  panel: { side: 'right', width: 400, width_unit: 'px', min_width: 300, make_room: 'push', page_min_width: 700, start_open: false },
  window: { width: 440, width_unit: 'px', height: 620, height_unit: 'px', min_width: 300, min_height: 320, resizable: true, movable: true, radius: null, background: null, theme: null },
  launcher: { mode: 'button', shape: 'circle', position: 'right', icon: 'bot', accent: '#4f46e5', label: 'Chat', aria_label: 'Open chat', draggable: true } };
const HEADER = { rows: [{ left: [], center: [], right: ['session-title'] }] };
const SHELL = { chat_is: 'embed', narrow_follows_mobile: false, surface: { radius_px: 33 }, surround: { clip: true } };
const SESSIONS = [{ id: 'main', agent_id: 'agent-a', main_chat: true, title: 'Main' }, { id: 'second', agent_id: 'agent-a', title: 'Second' }];
// A conversation without a message yet: it opens by its id, but no list has it.
const EMPTY = { id: 'empty', agent_id: 'agent-a', title: 'New' };
// One the visitor archived: it too still opens by its id.
const ARCHIVED = { id: 'archived', agent_id: 'agent-a', title: 'Old', status: 'archived' };

/** The app's stub: the descriptor with `widget` over the shipped values, one returning guest and two conversations. */
function appServer(widget) {
  return createServer(async (request, response) => {
    const url = new URL(request.url, 'http://app');
    const headers = { 'access-control-allow-origin': '*' };
    const json = (status, value) => { response.writeHead(status, { ...headers, 'content-type': 'application/json' }); response.end(JSON.stringify(value)); };
    const at = url.pathname.replace('/api/v3', '');
    if (url.pathname.startsWith('/api/')) {
      if (at.endsWith('/descriptor')) {
        return json(200, { agent: { id: 'agent-a', name: 'Shop helper' }, config: {}, visitors: true, welcome: null, guest_notice: null,
          widget: { ...WIDGET, ...widget, panel: { ...WIDGET.panel, ...widget.panel } },
          web_chat: { 'chat-header.json': HEADER, 'chat-shell.json': SHELL } });
      }
      if (at.endsWith('/access-mode')) return json(200, { guest_access: true });
      if (at.endsWith('/guest') || at.endsWith('/resume')) {
        return json(200, { token: 'fixture', resume_token: 'returning', expires_at: Date.now() / 1000 + 3600, user: { user_id: 'guest', is_guest: true } });
      }
      if (at.endsWith('/main-chat/open')) return json(200, { session_id: 'main' });
      if (at === '/sessions') return json(200, { sessions: SESSIONS });
      const session = [...SESSIONS, EMPTY, ARCHIVED].find((item) => at === '/sessions/' + item.id);
      if (session) return json(200, { session, messages: [], runs: [], last_seq: 0, access: { can_send: true, can_control: true, can_manage_queue: true } });
      return json(404, {});
    }
    try {
      const file = path.join(ROOT, path.normalize(url.pathname === '/embed/agent-a' ? '/web/embed/embed.html' : url.pathname));
      if (!file.startsWith(ROOT + path.sep + 'web' + path.sep)) throw new Error('outside');
      const bytes = await readFile(file);
      response.writeHead(200, { ...headers, 'content-type': TYPES[path.extname(file)] || 'application/octet-stream' });
      response.end(bytes);
    } catch { json(404, {}); }
  });
}
/** The client's website: two pages of ordinary content with a menu fixed to the top right, and the widget's script tag. */
function clientServer(appOrigin, attributes) {
  return createServer((request, response) => {
    response.writeHead(200, { 'content-type': 'text/html; charset=utf-8' });
    response.end(`<!doctype html><meta name="viewport" content="width=device-width,initial-scale=1"><title>Client</title>
      <style>html,body{margin:0;width:100%}main{padding:24px;font:16px/1.5 system-ui}nav{position:fixed;top:0;right:var(--webagent-panel-width,0px);padding:12px;background:#eee}</style>
      <nav>Menu</nav><main><h1>${request.url === '/two' ? 'Page two' : 'Page one'}</h1><p>${'Words on the client website. '.repeat(60)}</p></main>
      <script src="${appOrigin}/web/embed/loader.js" data-agent="agent-a" ${attributes} async></script>`);
  });
}
/** A client page whose own box holds the chat, with `box` as its style; the script tag stands before the box, as in a page's head. */
function boxServer(appOrigin, attributes, box) {
  return createServer((request, response) => {
    response.writeHead(200, { 'content-type': 'text/html; charset=utf-8' });
    response.end(`<!doctype html><meta name="viewport" content="width=device-width,initial-scale=1"><title>Client</title><style>body{margin:0}main{padding:24px}</style>
      <body><script src="${appOrigin}/web/embed/loader.js" data-agent="agent-a" ${attributes}></script>
      <main><h1>Contact us</h1><p>${'Words on the client website. '.repeat(120)}</p><div id="chat" style="${box}"></div><p>After</p></main>`);
  });
}
const listen = (server) => new Promise((resolve) => server.listen(0, '127.0.0.1', () => resolve(server.address().port)));

/** The visitor goes to another of their chats: only the chat itself does that, never the website. */
const choose = async (frame, id) => {
  // A first message connects them as a guest.
  await frame.locator('.composer-input').fill('Hello');
  await frame.locator('.composer-btn-send').click();
  await frame.locator('#chat-panel[data-session]:not([data-session=""])').waitFor({ state: 'attached' });
  await frame.locator('#chat-panel').evaluate((root, id) => root.attachChat({ id }), id);
};

/** Runs `body` on the client website with the widget set up as given, at the given screen size. */
async function onWebsite({ widget = {}, attributes = '', box = null, width = 1280, height = 800, touch = false }, body) {
  const app = appServer(widget);
  // Two host names make the app and the website different origins, as in real use.
  const appOrigin = `http://localhost:${await listen(app)}`;
  const client = box === null ? clientServer(appOrigin, attributes) : boxServer(appOrigin, attributes, box);
  const site = `http://127.0.0.1:${await listen(client)}`;
  let browser = null;
  try {
    const { chromium } = await import(process.env.PLAYWRIGHT_MODULE || 'playwright');
    browser = await chromium.launch({ headless: true, executablePath: process.env.CHROMIUM_PATH, args: ['--no-sandbox'] });
    const context = await browser.newContext({ viewport: { width, height }, hasTouch: touch, isMobile: touch });
    const page = await context.newPage();
    const errors = [];
    page.on('pageerror', (error) => errors.push(error.message));
    const visit = async (at) => {
      await page.goto(site + at);
      await page.waitForFunction((placed) => window.WebAgentWidget && (placed || document.querySelector('[data-webagent-widget]').shadowRoot.querySelector('.wa-launcher-main')), box !== null && attributes.includes('#chat'));
      // Ready, and the panel's own opening (or not) settled.
      await page.evaluate(() => window.WebAgentWidget.setTheme('auto'));
    };
    const shell = page.locator('.wa-chat-window');
    const frame = page.frameLocator('iframe');
    const pageWidth = () => page.evaluate(() => Math.round(document.body.getBoundingClientRect().width));
    const launch = () => page.locator('.wa-launcher-main').click();
    const shot = async (name) => { if (process.env.SHOT) await page.screenshot({ path: `${process.env.SHOT}/side-panel-${name}.png` }); };
    await visit('/');
    await body({ page, visit, shell, frame, pageWidth, launch, shot });
    assert.deepEqual(errors, []);
  } finally {
    await browser?.close();
    for (const server of [client, app]) await new Promise((resolve) => server.close(resolve));
  }
}

test('the side panel pushes the page over, stays open in the same conversation on the next page, and stays closed once closed', async () => {
  await onWebsite({ widget: { layout: 'panel' } }, async ({ page, visit, shell, frame, pageWidth, launch, shot }) => {
    assert.equal(await shell.isVisible(), false, 'closed on a first visit');
    assert.equal(await pageWidth(), 1280);
    await launch();
    await frame.locator('.composer-input').waitFor();
    assert.deepEqual(await shell.boundingBox(), { x: 880, y: 0, width: 400, height: 800 }, 'full height at the right edge');
    assert.equal(await pageWidth(), 880, 'the page keeps the rest');
    assert.equal(await page.locator('nav').evaluate((nav) => Math.round(nav.getBoundingClientRect().right)), 880, 'the page can move a fixed menu with --webagent-panel-width');
    assert.equal(await frame.locator('.chat-surface').evaluate((card) => getComputedStyle(card).borderRadius), '0px', 'square corners');
    assert.equal(await frame.locator('.chat-window-close').isVisible(), true, 'a close button in view');
    await shot('open');
    // The inner edge resizes it; the size is the visitor's from then on.
    await page.mouse.move(882, 400);
    await page.mouse.down();
    await page.mouse.move(802, 400, { steps: 4 });
    await page.mouse.up();
    assert.equal((await shell.boundingBox()).width, 480);
    assert.equal(await pageWidth(), 800);
    await choose(frame, 'second');
    await visit('/two');
    assert.equal(await shell.isVisible(), true, 'still open on the next page');
    assert.equal((await shell.boundingBox()).width, 480, 'at the width the visitor chose');
    assert.equal(await pageWidth(), 800);
    await frame.locator('#chat-panel[data-session="second"]').waitFor({ timeout: 10000 });
    await frame.locator('.chat-window-close').click();
    await shell.waitFor({ state: 'hidden' });
    assert.equal(await pageWidth(), 1280, 'the page has its width back');
    await visit('/');
    assert.equal(await shell.isVisible(), false, 'closed stays closed');
  });
});

test('a new conversation without a message yet is also the one on the next page', async () => {
  await onWebsite({ widget: { layout: 'panel' } }, async ({ page, visit, frame, launch }) => {
    await launch();
    await choose(frame, 'empty');
    await visit('/two');
    await frame.locator('#chat-panel[data-session]').waitFor({ timeout: 10000 });
    assert.equal(await frame.locator('#chat-panel').getAttribute('data-session'), 'empty');
  });
});

test('the panel slides over the page where pushing would leave it too narrow, or when the owner chose that', async () => {
  await onWebsite({ widget: { layout: 'panel', panel: { start_open: true } }, width: 1000 }, async ({ shell, frame, pageWidth, launch, shot }) => {
    assert.equal(await shell.isVisible(), false, 'it does not open by itself over the page');
    await launch();
    await frame.locator('.composer-input').waitFor();
    assert.deepEqual(await shell.boundingBox(), { x: 600, y: 0, width: 400, height: 800 });
    assert.equal(await pageWidth(), 1000);
    await shot('over');
  });
  await onWebsite({ widget: { layout: 'panel', panel: { make_room: 'over' } } }, async ({ shell, pageWidth, launch }) => {
    await launch();
    assert.equal((await shell.boundingBox()).width, 400);
    assert.equal(await pageWidth(), 1280);
  });
});

test('the owner sets a width as a share of the window, the left side and an open start', async () => {
  await onWebsite({ widget: { layout: 'panel', panel: { side: 'left', width: 25, width_unit: '%', start_open: true } }, attributes: 'data-theme="light"' }, async ({ page, shell, frame, pageWidth, shot }) => {
    await shell.waitFor();
    await frame.locator('.composer-input').waitFor();
    // A theme change draws the launcher again, which must not bring it back over the open chat.
    await page.evaluate(() => window.WebAgentWidget.setTheme('dark'));
    await page.locator('[data-webagent-widget][data-theme="dark"]').waitFor({ state: 'attached' });
    assert.equal(await page.locator('.wa-chat-launcher').isVisible(), false, 'no launcher over the open panel');
    assert.deepEqual(await shell.boundingBox(), { x: 0, y: 0, width: 320, height: 800 });
    assert.equal(await pageWidth(), 960);
    assert.equal(await page.evaluate(() => Math.round(document.body.getBoundingClientRect().left)), 320);
    assert.equal(await page.evaluate(() => document.activeElement === document.body), true, 'opening by itself takes no focus');
    await shot('left');
  });
});

test('a phone keeps the floating window', async () => {
  await onWebsite({ widget: { layout: 'panel', panel: { start_open: true } }, width: 390, height: 844, touch: true }, async ({ page, shell, frame, pageWidth, launch, shot }) => {
    assert.equal(await shell.isVisible(), false);
    await launch();
    await frame.locator('.composer-input').waitFor();
    const box = await shell.boundingBox();
    assert.equal(Math.round(box.width), 358);
    assert.ok(box.height <= 676, `about 80% of the height: ${box.height}`);
    assert.equal(await pageWidth(), 390);
    await page.waitForFunction(() => getComputedStyle(document.querySelector('[data-webagent-widget]').shadowRoot.querySelector('.wa-chat-window')).borderRadius === '33px');
    assert.equal(await frame.locator('.chat-window-close').isVisible(), false, 'the panel’s close button stays out of the window');
    await shot('phone');
  });
});

test('a website picks its own layout and side in its script tag', async () => {
  await onWebsite({ widget: { layout: 'panel' }, attributes: 'data-layout="floating"' }, async ({ shell, pageWidth, launch }) => {
    await launch();
    assert.deepEqual([(await shell.boundingBox()).width, (await shell.boundingBox()).height], [440, 620]);
    assert.equal(await pageWidth(), 1280);
  });
  await onWebsite({ attributes: 'data-layout="panel" data-side="left"' }, async ({ shell, launch }) => {
    await launch();
    assert.deepEqual(await shell.boundingBox(), { x: 0, y: 0, width: 400, height: 800 });
  });
});

test('the floating window takes the owner’s size, in pixels or a share of the window, until the visitor resizes it', async () => {
  await onWebsite({ widget: { window: { ...WIDGET.window, width: 50, width_unit: '%', height: 500 } } }, async ({ page, visit, shell, frame, launch }) => {
    await launch();
    await frame.locator('.composer-input').waitFor();
    let box = await shell.boundingBox();
    assert.deepEqual([box.width, box.height], [640, 500]);
    await choose(frame, 'second');
    await visit('/two');
    assert.equal(await shell.isVisible(), false, 'the floating window starts closed on each page');
    await launch();
    await frame.locator('#chat-panel[data-session="second"]').waitFor({ timeout: 10000 });
    await page.mouse.move(box.x + 2, 500);
    await page.mouse.down();
    await page.mouse.move(box.x + 102, 500, { steps: 4 });
    await page.mouse.up();
    box = await shell.boundingBox();
    assert.equal(box.width, 540);
    await visit('/');
    await launch();
    assert.equal((await shell.boundingBox()).width, 540, 'the visitor’s own size is kept');
  });
});

test('the chat fills a box in the page: always open, no launcher, no window buttons, the same conversation on the next page', async () => {
  await onWebsite({ widget: { layout: 'panel', panel: { start_open: true } }, attributes: 'data-target="#chat"', box: 'height:500px;width:600px' }, async ({ page, visit, shell, frame, pageWidth, shot }) => {
    await frame.locator('.composer-input').waitFor();
    const same = () => page.evaluate(() => {
      const [box, chat] = [document.querySelector('#chat'), document.querySelector('[data-webagent-widget]').shadowRoot.querySelector('.wa-chat-window')].map((el) => el.getBoundingClientRect());
      return ['left', 'top', 'width', 'height'].every((key) => Math.abs(box[key] - chat[key]) < 1) && [box.width, box.height].join('x');
    });
    await page.waitForFunction(() => document.querySelector('[data-webagent-widget]').shadowRoot.querySelector('.wa-chat-window').style.visibility === '');
    assert.equal(await same(), '600x500', 'exactly the box');
    assert.equal(await pageWidth(), 1280, 'no room is made beside the page');
    assert.equal(await page.locator('.wa-chat-launcher').count(), 0);
    assert.equal(await frame.locator('.chat-window-close:visible, .chat-window-minimize:visible, .chat-window-grip:visible').count(), 0);
    assert.deepEqual(await page.evaluate(() => [scrollY, document.activeElement === document.body]), [0, true], 'it leaves the page where it is, and its focus');
    await page.evaluate(async () => { await window.WebAgentWidget.close(); await window.WebAgentWidget.minimize(); });
    assert.equal(await shell.isVisible(), true, 'there is nothing to close it to');
    await choose(frame, 'second');
    await visit('/two');
    await frame.locator('#chat-panel[data-session="second"]').waitFor({ timeout: 10000 });
    await page.setViewportSize({ width: 1280, height: 520 });
    await page.evaluate(() => window.WebAgentWidget.open());
    await page.waitForFunction(() => { const box = document.querySelector('#chat').getBoundingClientRect(); return box.bottom <= innerHeight + 1; });
    await shot('in-page');
  });
});

test('a box without a height gets one, on a phone too; a missing box leaves the usual layout', async () => {
  const height = (page) => page.evaluate(() => Math.round(document.querySelector('#chat').getBoundingClientRect().height));
  await onWebsite({ attributes: 'data-target="#chat"', box: '', width: 390, height: 844, touch: true }, async ({ page, frame, shot }) => {
    await frame.locator('.composer-input').waitFor();
    assert.equal(await height(page), 600);
    assert.equal(await page.evaluate(() => document.documentElement.scrollWidth), 390, 'nothing runs off the side');
    await shot('in-page-phone');
  });
  await onWebsite({ attributes: 'data-target="#chat"', box: 'min-height:450px' }, async ({ page }) => assert.equal(await height(page), 450));
  // A low box is kept, up to the chat's own minimum of 320px.
  const chat = (page) => page.evaluate(() => Math.round(document.querySelector('[data-webagent-widget]').getBoundingClientRect().height));
  for (const [box, boxHeight] of [['height:300px', 300], ['height:320px', 320], ['min-height:200px', 320]]) {
    await onWebsite({ attributes: 'data-target="#chat"', box }, async ({ page }) => assert.deepEqual([await chat(page), await height(page)], [320, boxHeight], box));
  }
  await onWebsite({ attributes: 'data-target="#nowhere"', box: '' }, async ({ shell, launch }) => {
    await launch();
    assert.equal(await shell.isVisible(), true, 'the floating window');
  });
});

test('a chat archived meanwhile does not open again on the next page', async () => {
  await onWebsite({ widget: { layout: 'panel' } }, async ({ visit, frame, launch }) => {
    await launch();
    await choose(frame, 'archived');
    await frame.locator('#chat-panel[data-session="archived"]').waitFor({ state: 'attached' });
    await visit('/two');
    await frame.locator('#chat-panel[data-session="main"]').waitFor({ state: 'attached' });
  });
});

test('removed while it still loads, the widget gives the page its full width back', async () => {
  await onWebsite({ widget: { layout: 'panel' } }, async ({ page, pageWidth, launch, frame }) => {
    await launch();
    await frame.locator('.composer-input').waitFor();
    assert.equal(await pageWidth(), 880);
    let release;
    const held = new Promise((resolve) => { release = resolve; });
    await page.route('**/descriptor?**', async (route) => { await held; await route.continue().catch(() => {}); });
    await page.goto(new URL('/two', page.url()).href);
    await page.locator('html[data-webagent-panel]').waitFor({ state: 'attached' });
    assert.equal(await pageWidth(), 880, 'the room is made before the widget is there');
    await page.evaluate(() => window.WebAgentWidget.destroy());
    await page.locator('html:not([data-webagent-panel])').waitFor({ state: 'attached' });
    assert.equal(await pageWidth(), 1280);
    release();
    await page.waitForTimeout(300);
    assert.equal(await pageWidth(), 1280, 'nor does the late answer take it again');
  });
});

test('a hover text leaves the frame as it is, and the chat list asks for the website layout\'s rows', async () => {
  await onWebsite({}, async ({ page, frame, launch }) => {
    const lists = [];
    page.on('request', (request) => { const url = new URL(request.url()); if (url.searchParams.has('groups')) lists.push(url.searchParams.get('profile')); });
    await launch();
    await choose(frame, 'second');
    const size = () => page.locator('iframe').evaluate((item) => { const box = item.getBoundingClientRect(); return [box.width, box.height].map(Math.round); });
    const before = await size();
    const title = frame.locator('.chat-session-title');
    await title.evaluate((item) => item.setAttribute('title', 'What this button does'));
    await page.mouse.move(5, 5);
    await title.hover();
    await frame.getByRole('tooltip').waitFor();
    await page.waitForTimeout(300);
    assert.deepEqual(await size(), before, 'the website beside the chat stays free to press');
    await title.click();
    await frame.locator('.chat-shelf').waitFor();
    for (let i = 0; i < 50 && !lists.length; i += 1) await page.waitForTimeout(100);
    assert.ok(lists.length && lists.every((profile) => profile === 'widget'), JSON.stringify(lists));
  });
});
