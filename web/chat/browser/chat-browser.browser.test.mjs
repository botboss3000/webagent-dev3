// Browser fixture: the browser of a chat inside the chat (card.js, stage.js, the Chat options row), with a stand-in for
// the browser's worker. Checks the card's life over two runs, the picture, opening and closing over the conversation with
// the message box in reach, the move from and to the Browser page, a reload, the tab pictures, and another device.
import http from 'node:http';
import fs from 'node:fs/promises';
import path from 'node:path';
import assert from 'node:assert/strict';
const { chromium } = await import(process.env.PLAYWRIGHT_MODULE || 'playwright');
const root = path.resolve(new URL('../../..', import.meta.url).pathname);

// One tab for each address the agent opens, blue pictures; keeps what a call says about its run.
const FAKE = `const post = (type, data = {}) => self.postMessage({ type, ...data });
let tabs = []; let active = 0;
const tell = () => { post('tabs', { tabs: tabs.map((tab) => ({ ...tab, active: tab.id === active })) });
  post('state', { state: { url: tabs.find((tab) => tab.id === active)?.url || 'about:blank', title: '', back: false, forward: false, loading: false, tabs: tabs.map((tab) => ({ ...tab, active: tab.id === active })) } }); };
const picture = async (id) => { const c = new OffscreenCanvas(320, 200); const p = c.getContext('2d'); p.fillStyle = '#36c'; p.fillRect(0, 0, 320, 200);
  post('picture', { tab: id, picture: new FileReaderSync().readAsDataURL(await c.convertToBlob({ type: 'image/jpeg' })) }); };
self.onmessage = async ({ data }) => {
  if (data.type === 'start') { new BroadcastChannel('told').postMessage('start');
    const paper = data.canvas.getContext('2d'); paper.fillStyle = '#dde'; paper.fillRect(0, 0, 9999, 9999);
    tabs = data.tabs; active = tabs.find((tab) => tab.active)?.id || 0; setTimeout(() => { post('ready'); tell(); }, 300); return; }
  if (data.type === 'input') return;
  const { id, name, args } = data;
  if (name === 'agent') { const { session, run, args: { url } } = args.call; await new Promise((done) => setTimeout(done, 400));
    active = tabs.length + 1; tabs = [...tabs, { id: active, chat: session, mine: false, used: Date.now(), run: { id: run, at: Date.now() }, seen: [url], url, title: 'Page <b>' + active + '</b>', ok: true }];
    tell(); await picture(active); return post('done', { id, value: { output: { url, tab: active } } }); }
  if (name === 'tab') { active = args.id; tell(); }
  if (name === 'pictures') { new BroadcastChannel('told').postMessage('pictures'); return; } // never answers
  post('done', { id, value: name === 'save' ? { storage: {}, asChrome: [] } : { ok: true } });
};`;
const index = await fs.readFile(root + '/web/index.html', 'utf8');
const styles = [...index.matchAll(/<link rel="stylesheet"[^>]+>/g)].map(([link]) => link).join('');
const PAGE = `<!doctype html><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1">${styles}<link rel="stylesheet" href="/web/chat/chat.css"><link rel="stylesheet" href="/web/chat/messages/messages.css">
<style>body{margin:0;height:100dvh;display:flex}#page-body{flex:1;min-width:0;display:flex}#chat{width:400px;height:100dvh;display:flex}#composer{height:90px}#composer>*{width:100%;height:80px;background:#8884}
@media(max-width:700px){#page-body{display:none}#chat{width:100%}}</style>
<body><div class="content-body" id="page-body"></div><div id="chat" data-chat-mount><div class="chat-surface"><header class="chat-panel-head"></header>
<div id="chat-messages" class="chat-messages"><div id="chat-messages-inner" class="chat-messages-inner" style="padding-block:60px 120px;display:flex;flex-direction:column;gap:8px"></div></div><footer id="composer"><button id="open">Chat options</button></footer></div></div>
<script type="module" src="/boot.js"></script>`;
const BOOT = `import { linkAgentBrowser } from '/web/pages/agent/browser/agent-link.js?v=1';
import { render } from '/web/pages/agent/page.js';
import { openOptionsPanel } from '/web/chat/controls/chat-options/panel.js';
import { panelItem } from '/web/chat/controls/browser/browser.js';
import { answerBack, consumeBack } from '/web/shell/history-back.js';
const agents = [{ id: 'one', name: 'One', canManage: true, browserControl: true }];
linkAgentBrowser({ userId: 'u', agents: () => agents });
const surface = document.getElementById('chat');
const list = document.getElementById('chat-messages-inner');
if (innerWidth <= 700) { surface.dataset.profile = 'mobile'; document.documentElement.dataset.themeMode = 'light'; }
window.row = (id, run, html = id) => { const row = document.createElement('div'); row.className = 'bubble-row'; Object.assign(row.dataset, { publicId: id, runId: run }); row.innerHTML = html; list.append(row); };
window.runs = (...runs) => surface.dispatchEvent(new CustomEvent('chat:runs', { bubbles: true, detail: { runs: runs.map(([id, status]) => ({ id, status, created_at: 1 })) } }));
window.chat = (id) => { surface.dataset.session = id; surface.dispatchEvent(new CustomEvent('chat:session', { bubbles: true, detail: { session: { id, agent_id: 'one' } } })); };
window.page = () => { const host = document.getElementById('page-body'); host.replaceChildren(); render(host, { route: '/agents/one/browser', me: { user_id: 'u' }, agents }); };
window.options = (both) => { surface.chatClient = { controls: async () => (both ? { browser: { browser: 'server', chosen_by: 'agent' } } : {}), browser: async () => {} };
  return openOptionsPanel({ anchor: document.getElementById('open'), label: 'Chat options', build: async (context) => [await panelItem(context)] }).then(Boolean); };
window.order = () => [...list.children].map((node) => (node.classList.contains('chat-browser-card') ? 'CARD' : node.dataset.publicId));
window.starts = 0; window.asked = 0; new BroadcastChannel('told').onmessage = ({ data }) => { if (data === 'start') window.starts++; else window.asked++; };
if (innerWidth <= 700) { answerBack(); addEventListener('popstate', consumeBack); }
window.up = true;`;
const types = { '.css': 'text/css', '.json': 'application/json', '.js': 'text/javascript', '.svg': 'image/svg+xml' };
const work = { waiting: [], results: 0 };
const ANYWHERE = { unrestricted: true, sites: [], blocked: [] };
let rules = ANYWHERE; // where the person may go
const server = http.createServer(async (req, res) => {
  const { pathname } = new URL(req.url, 'http://localhost');
  if (pathname === '/api/v3/auth/me') { res.end('{"csrf_token":"t"}'); return; }
  if (pathname === '/api/v3/browser/page/rules') { res.end(JSON.stringify(rules)); return; }
  if (pathname.startsWith('/api/v3/browser/page/work')) {
    const step = path.basename(pathname);
    if (step === 'result') work.results++;
    if (step !== 'work') { res.end('{}'); return; }
    await new Promise((done) => { setTimeout(done, 60); });
    res.end(JSON.stringify({ call: work.waiting.shift() ?? null }));
    return;
  }
  const made = { '/': ['text/html', PAGE], '/boot.js': [types['.js'], BOOT], '/web/pages/agent/browser/worker.js': [types['.js'], FAKE] }[pathname];
  try {
    if (made) { res.setHeader('content-type', made[0]); res.end(made[1]); return; }
    const file = path.resolve(root, '.' + pathname);
    if (!file.startsWith(root + '/web/') && !file.startsWith(root + '/config/ui/')) throw Error('outside');
    const bytes = await fs.readFile(file);
    res.setHeader('content-type', types[path.extname(file)] || 'application/octet-stream');
    res.end(bytes);
  } catch { res.statusCode = 404; res.end('missing'); }
});
await new Promise((done) => { server.listen(0, '127.0.0.1', done); });
const base = 'http://127.0.0.1:' + server.address().port;

let browser;
async function check(phone) {
  const context = await browser.newContext(phone ? { viewport: { width: 390, height: 800 }, hasTouch: true, isMobile: true, colorScheme: 'light' } : { viewport: { width: 1280, height: 800 }, colorScheme: 'dark' });
  const page = await context.newPage();
  page.setDefaultTimeout(8000);
  const errors = [];
  page.on('pageerror', (error) => errors.push(error.message));
  const shot = (name) => process.env.SHOTS && page.screenshot({ path: `${process.env.SHOTS}/chat-browser-${phone ? 'phone' : 'desktop'}-${name}.png` });
  const card = page.locator('.chat-browser-card');
  const stage = page.locator('.chat-browser-stage');
  const press = (target) => (phone ? target.tap() : target.click());
  const order = () => page.evaluate(() => window.order());
  const open = async () => { await page.goto(base); await page.waitForFunction(() => window.up); };
  const call = async (id, url) => {
    const before = work.results;
    work.waiting.push({ id, session: 's', args: { action: 'open', url }, sites: [], blocked: [] });
    for (let i = 0; i < 160 && work.results === before; i++) await page.waitForTimeout(50);
    assert.equal(work.results, before + 1);
  };

  await open();
  await page.evaluate(() => { window.row('u1', 'r1'); window.chat('s'); window.runs(['r1', 'running']); });
  await page.waitForTimeout(400);
  assert.equal(await card.count(), 0, 'no card before the agent uses the browser');
  // The first call: the card comes at once, then stays at the end of the run.
  const first = call('c1', 'https://www.shop.example/a');
  await card.getByText('The browser starts…').waitFor();
  await first;
  await card.locator('img').waitFor();
  assert.match(await card.textContent(), /shop\.examplePage <b>1<\/b>Show the browser/);
  await page.evaluate(() => window.row('a1', 'r1'));
  await page.waitForFunction(() => window.order().join() === 'u1,a1,CARD');
  // The run is over: what follows goes under the card, until a later run uses the browser.
  await page.evaluate(() => { window.runs(['r1', 'completed'], ['r2', 'running']); window.row('u2', 'r2'); });
  await page.waitForTimeout(100);
  assert.deepEqual(await order(), ['u1', 'a1', 'CARD', 'u2']);
  await shot('card');
  await call('c2', 'https://news.example/b');
  await page.waitForFunction(() => window.order().join() === 'u1,a1,u2,CARD');
  await card.getByText('news.example').waitFor();
  await page.evaluate(() => window.runs(['r1', 'completed'], ['r2', 'completed']));

  // Pressed, the browser covers the conversation; the message box stays free.
  await press(card);
  await stage.locator('.agent-browser canvas').waitFor();
  const room = await page.evaluate(() => {
    const box = (what) => document.querySelector(what).getBoundingClientRect();
    const [stage, composer, picture, bar, chat] = ['.chat-browser-stage', '#composer', '.chat-browser-stage canvas', '.agent-browser-bar input', '#chat'].map(box);
    return { chat: chat.width - stage.width, gap: composer.top - stage.bottom, picture: picture.width - stage.width, tall: picture.height, bar: bar.width, wide: document.documentElement.scrollWidth - innerWidth };
  });
  assert.ok(Math.abs(room.chat) <= 1 && Math.abs(room.gap) <= 1 && Math.abs(room.picture) <= 2 && room.tall > 400 && room.bar >= 130 && room.wide <= 0, JSON.stringify(room));
  assert.equal(await card.isVisible(), false, 'nothing shows through at the message box');
  await shot('open');
  await page.evaluate(() => { document.getElementById('composer').style.height = '200px'; });
  await page.waitForFunction(() => Math.abs(document.querySelector('.chat-browser-stage').getBoundingClientRect().bottom - document.getElementById('composer').getBoundingClientRect().top) <= 1);
  await page.evaluate(() => { document.getElementById('composer').style.height = ''; });
  // The message box of Point: on a phone it takes the place of the chat's own.
  const boxes = await page.evaluate(() => {
    const own = document.createElement('div');
    own.className = 'agent-browser-comment is-shown';
    document.querySelector('.agent-browser').append(own);
    const seen = [getComputedStyle(document.getElementById('composer')).visibility, Math.round(document.getElementById('chat').getBoundingClientRect().bottom - own.getBoundingClientRect().bottom)];
    own.remove();
    return [...seen, getComputedStyle(document.getElementById('composer')).visibility];
  });
  assert.deepEqual(boxes, phone ? ['hidden', 0, 'visible'] : ['visible', boxes[1], 'visible']);
  assert.ok(phone || boxes[1] >= 80, String(boxes));
  await press(stage.getByLabel('Close the browser'));
  await stage.waitFor({ state: 'detached' });
  assert.equal(await card.evaluate((node) => node.querySelector('.chat-browser-show') === document.activeElement), true, 'the focus is back on the card');
  assert.equal(await page.evaluate(() => window.starts), 1, 'one browser all along');

  // The run went on in the server browser while the app was closed: the line says so and brings it back.
  await page.evaluate(() => {
    window.brought = [];
    let browser = { browser: 'server', chosen_by: 'away' };
    document.getElementById('chat').chatClient = { controls: async () => ({ browser }), browser: async (...sent) => { window.brought.push(sent); browser = null; } };
    window.runs(['r1', 'completed'], ['r2', 'completed'], ['r3', 'running']);
  });
  const bring = card.getByRole('button', { name: 'Bring it back' });
  await bring.waitFor();
  await card.locator('.chat-browser-says', { hasText: 'The app was closed, so the agent goes on' }).waitFor();
  assert.equal(await card.locator('.chat-browser-show').isVisible(), false);
  assert.ok(await bring.evaluate((node) => node.getBoundingClientRect().height) >= (phone ? 44 : 24));
  await shot('moved');
  // A website's chat says it too, without the button: it may not change which browser the agent uses.
  const website = (on) => page.evaluate((on) => {
    if (on) globalThis.__agentBrowserDoor = { website: true }; else delete globalThis.__agentBrowserDoor;
    document.dispatchEvent(new Event('visibilitychange'));
  }, on);
  await website(true);
  await bring.waitFor({ state: 'hidden' });
  assert.ok(await card.locator('.chat-browser-says').isVisible());
  await website(false);
  await bring.waitFor();
  await press(bring);
  await card.locator('.chat-browser-show').waitFor();
  assert.deepEqual(await page.evaluate(() => window.brought), [['s', { browser: 'page' }]]);
  assert.equal(await bring.count(), 0);
  // The person's own browser closes while this page stays open: the line comes by itself, and brings the run back there.
  await page.evaluate(() => {
    window.brought = [];
    window.browser = null;
    document.getElementById('chat').chatClient = { controls: async () => ({ browser: window.browser, browser_home: 'own' }), browser: async (...sent) => { window.brought.push(sent); window.browser = null; } };
    document.dispatchEvent(new Event('visibilitychange'));
  });
  await page.waitForTimeout(100);
  assert.equal(await bring.count(), 0);
  await page.evaluate(() => { window.browser = { browser: 'server', chosen_by: 'away' }; });
  await bring.waitFor({ timeout: 15000 });
  await card.locator('.chat-browser-says', { hasText: 'The browser with the extension was closed' }).waitFor();
  await shot('moved-own');
  await press(bring);
  await bring.waitFor({ state: 'hidden' });
  assert.deepEqual(await page.evaluate(() => window.brought), [['s', { browser: 'own' }]]);
  // The chat is opened again while that request is under way: the old card stays gone when its answer comes.
  await page.evaluate(() => {
    const surface = document.getElementById('chat');
    surface.chatClient = { controls: async () => ({ browser: { chosen_by: 'away' } }), browser: () => new Promise((done) => { window.answer = done; }) };
    document.dispatchEvent(new Event('visibilitychange'));
  });
  await bring.waitFor();
  await press(bring);
  await page.waitForFunction(() => window.answer);
  await page.evaluate(() => { document.getElementById('chat').chatClient.controls = async () => ({ browser: null }); window.chat('s'); });
  await card.locator('.chat-browser-show').waitFor();
  await page.evaluate(async () => { window.answer(); await new Promise((done) => { setTimeout(done, 300); }); });
  assert.equal(await card.count(), 1, 'one card');
  await page.evaluate(() => window.runs(['r1', 'completed'], ['r2', 'completed']));

  // The Chat options row: the pictures first, a press opens that tab in the chat.
  await page.evaluate(() => window.options(false));
  const row = page.locator('.chat-options-row', { hasText: 'Browser' });
  assert.match(await row.innerText(), /2 tabs/);
  assert.equal(await page.evaluate(() => window.asked), 0, 'the row waits for no new pictures');
  await press(row);
  const pictures = page.locator('.chat-browser-tab');
  await pictures.nth(1).waitFor();
  assert.deepEqual(await pictures.locator('.chat-browser-hint').allTextContents(), ['news.example', 'shop.example']);
  assert.equal(await pictures.locator('img').count(), 2);
  await page.waitForTimeout(400);
  await shot('row');
  await press(pictures.nth(1));
  await stage.waitFor();
  await page.waitForFunction(() => document.querySelector('.chat-browser-stage input')?.value === 'https://www.shop.example/a');
  // An agent kept to its sites: the bar offers them here too, above the conversation.
  rules = { unrestricted: false, sites: ['shop.example', 'news.example'], blocked: [] };
  await page.evaluate(() => document.dispatchEvent(new CustomEvent('browser-sites-changed')));
  const place = stage.locator('button.agent-browser-place');
  await place.getByText('https://www.shop.example/a').waitFor();
  assert.equal(await stage.getByLabel('Address').isVisible(), false);
  await press(place);
  const site = page.getByRole('menuitem', { name: 'news.example' });
  await site.waitFor();
  await page.waitForTimeout(400);
  assert.equal(await site.evaluate((node) => { const box = node.getBoundingClientRect(); return node.contains(document.elementFromPoint(box.left + box.width / 2, box.top + box.height / 2)); }), true, 'the sites are above the browser');
  await shot('sites');
  await press(site);
  await site.waitFor({ state: 'detached' });
  rules = ANYWHERE;
  await page.evaluate(() => document.dispatchEvent(new CustomEvent('browser-sites-changed')));
  await stage.getByLabel('Address').waitFor();

  // The Browser page takes it, the chat gives it back: one browser, at one place.
  if (!phone) {
    await page.evaluate(() => window.page());
    await page.locator('#page-body .agent-browser').waitFor();
    assert.equal(await stage.count(), 0);
    await press(card);
    await stage.locator('.agent-browser').waitFor();
    await page.getByText('The browser is open in the chat.').waitFor();
    await shot('both');
    await press(stage.getByLabel('Close the browser'));
    await page.locator('#page-body .agent-browser').waitFor();
    assert.equal(await page.getByText('The browser is open in the chat.').count(), 0);
    assert.equal(await page.locator('.agent-browser').count(), 1);
  } else {
    // Opened from Chat options, one back press closes the browser and stays in the chat.
    await page.goBack();
    await stage.waitFor({ state: 'detached' });
    assert.equal(await card.isVisible(), true);
  }

  // With Both the same row holds the pictures and the choice.
  await page.evaluate(() => window.options(true));
  await press(row);
  await page.locator('[data-choice="own"]').waitFor();
  assert.equal(await pictures.count(), 2);
  await shot('row-both');

  // After a reload the card is back with its picture, and no browser starts for it. The pictures are written a little later.
  await page.waitForTimeout(10_500);
  await open();
  await page.evaluate(() => { for (const [id, run] of [['u1', 'r1'], ['a1', 'r1'], ['u2', 'r2'], ['a2', 'r2'], ['u3', 'r3']]) window.row(id, run); window.chat('s'); window.runs(['r2', 'completed'], ['r3', 'running']); });
  await card.locator('img').waitFor();
  assert.deepEqual(await order(), ['u1', 'a1', 'u2', 'a2', 'CARD', 'u3']);
  assert.equal(await page.evaluate(() => window.starts), 0);
  // Another chat closes what is open and has no card.
  await press(card);
  await stage.locator('.agent-browser').waitFor();
  await page.evaluate(() => { document.getElementById('chat-messages-inner').replaceChildren(); window.chat('t'); });
  await stage.waitFor({ state: 'detached' });
  await page.waitForTimeout(200);
  assert.equal(await card.count(), 0);
  // The link of a chat whose tabs are elsewhere: said so, and opened here on a press.
  await page.evaluate(() => window.row('a9', 'r9', '<a href="/agent/one/browser?pageChat=t&pageTab=4&page=https%3A%2F%2Ffar.example%2F">Page</a>'));
  await card.getByText('It may be open in another window').waitFor();
  assert.match(await card.textContent(), /far\.example.*Open the page here/);
  await shot('elsewhere');
  await press(card);
  await stage.locator('.agent-browser').waitFor();
  assert.deepEqual(errors, []);
  await context.close();
}
try {
  browser = await chromium.launch({ headless: true, executablePath: process.env.CHROMIUM_PATH, args: ['--no-sandbox'] });
  for (const phone of [false, true]) await check(phone);
  console.log('The browser in the chat: ok');
} finally {
  await browser?.close();
  server.close();
}
