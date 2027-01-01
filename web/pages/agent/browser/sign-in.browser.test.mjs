// Browser fixture: the card that offers to save a sign-in (sign-in-card.js), over the website and in the chat of its tab, with a
// stand-in for the browser's worker. Checks its words, place and size, both answers, what is said after them, a card of
// another chat, and that it goes with its page. SHOTS=<folder> keeps pictures.
import http from 'node:http';
import fs from 'node:fs/promises';
import path from 'node:path';
import assert from 'node:assert/strict';
const { chromium } = await import(process.env.PLAYWRIGHT_MODULE || 'playwright');
const root = path.resolve(new URL('../../../..', import.meta.url).pathname);

// One tab of the chat `s`, and the cards the page's `offer` asks for; `say` of a card is what its Save answers.
const FAKE = `const post = (type, data = {}) => self.postMessage({ type, ...data });
let cards = []; let active = 1;
const tell = () => { const tabs = [{ id: 1, chat: 's' }, { id: 2, chat: 'other' }].map((tab) => ({ ...tab, title: 'Shop', url: 'https://shop.example/', active: tab.id === active }));
  post('state', { state: { url: 'https://shop.example/', title: 'Shop', back: false, forward: false, loading: false, tabs } });
  post('tabs', { tabs: tabs.map((tab) => ({ ...tab, used: 5, seen: [], ok: true, run: { id: 'r1', at: 5 } })) }); };
const show = () => post('sign-ins', { cards: cards.map(({ say, ...card }) => card) });
new BroadcastChannel('order').onmessage = ({ data }) => { cards = data; show(); };
self.onmessage = async ({ data: { type, id, name, args, canvas } }) => {
  if (type === 'start') { const paper = canvas.getContext('2d'); paper.fillStyle = '#eef'; paper.fillRect(0, 0, 9999, 9999); setTimeout(() => { post('ready'); tell(); }, 200); return; }
  if (type === 'input') return;
  let value = name === 'save' ? { storage: {}, asChrome: [] } : { ok: true };
  if (name === 'tab') { active = args.id; tell(); }
  if (name === 'signIn') {
    new BroadcastChannel('told').postMessage(args);
    const card = cards.find((each) => each.id === args.id);
    cards = []; show();
    await new Promise((done) => setTimeout(done, 200));
    value = args.yes ? card.say : { refused: true };
  }
  post('done', { id, value });
};`;

const index = await fs.readFile(root + '/web/index.html', 'utf8');
const styles = [...index.matchAll(/<link rel="stylesheet"[^>]+>/g)].map(([link]) => link).join('');
const PAGE = `<!doctype html><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1">${styles}<link rel="stylesheet" href="/web/chat/chat.css"><link rel="stylesheet" href="/web/chat/messages/messages.css">
<style>body{margin:0;height:100dvh;display:flex}#page-body{flex:1;min-width:0;display:flex}#chat{width:380px;height:100dvh;display:flex}@media(max-width:700px){body{flex-direction:column}#chat{width:100%;height:260px}}</style>
<body><div class="content-body" id="page-body"></div><div id="chat" data-chat-mount><div class="chat-surface"><div id="chat-messages" class="chat-messages"><div id="chat-messages-inner" class="chat-messages-inner"></div></div><footer id="composer"></footer></div></div>
<script type="module" src="/boot.js"></script>`;
const BOOT = `import { linkAgentBrowser } from '/web/pages/agent/browser/agent-link.js?v=1';
import { render } from '/web/pages/agent/page.js';
const agents = [{ id: 'one', name: 'One', canManage: true, browserControl: true }];
linkAgentBrowser({ userId: 'u', agents: () => agents });
const surface = document.getElementById('chat');
const row = Object.assign(document.createElement('div'), { className: 'bubble-row' });
Object.assign(row.dataset, { publicId: 'u1', runId: 'r1' });
document.getElementById('chat-messages-inner').append(row);
window.run = (status) => surface.dispatchEvent(new CustomEvent('chat:runs', { bubbles: true, detail: { runs: [{ id: 'r1', status, created_at: 1 }] } }));
surface.dataset.session = 's';
surface.dispatchEvent(new CustomEvent('chat:session', { bubbles: true, detail: { session: { id: 's', agent_id: 'one' } } }));
window.told = []; new BroadcastChannel('told').onmessage = ({ data }) => window.told.push(data);
const order = new BroadcastChannel('order'); window.offer = (...cards) => order.postMessage(cards);
const host = document.getElementById('page-body');
render(host, { route: '/agents/one/browser', me: { user_id: 'u' }, agents });
window.leave = () => document.querySelector('.agent-browser').remove();
window.up = true;`;
const types = { '.css': 'text/css', '.json': 'application/json', '.js': 'text/javascript', '.svg': 'image/svg+xml' };
const server = http.createServer(async (req, res) => {
  const { pathname } = new URL(req.url, 'http://localhost');
  if (pathname === '/api/v3/auth/me') { res.end('{"csrf_token":"t"}'); return; }
  if (pathname === '/api/v3/browser/page/rules') { res.end('{"unrestricted":true,"sites":[],"blocked":[]}'); return; }
  if (pathname.startsWith('/api/v3/browser/page/work')) { await new Promise((done) => { setTimeout(done, 300); }); res.end('{"call":null}'); return; }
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
  const context = await browser.newContext({ ...(phone ? { viewport: { width: 390, height: 844 }, hasTouch: true, isMobile: true, colorScheme: 'light' } : { viewport: { width: 1280, height: 800 }, colorScheme: 'dark' }) });
  const page = await context.newPage();
  page.setDefaultTimeout(6000);
  const errors = [];
  page.on('pageerror', (error) => errors.push(error.message));
  const shot = (name) => process.env.SHOTS && page.screenshot({ path: `${process.env.SHOTS}/sign-in-${phone ? 'phone' : 'desktop'}-${name}.png` });
  const over = page.locator('.agent-browser-stage > .sign-in-card');
  const inChat = page.locator('.chat-browser-card > .sign-in-card');
  const button = (card, name) => card.getByRole('button', { name, exact: true });
  const press = (target) => (phone ? target.tap() : target.click());
  const offer = (...cards) => page.evaluate((all) => window.offer(...all), cards);
  const gone = async () => { await over.waitFor({ state: 'hidden' }); await inChat.waitFor({ state: 'hidden' }); };
  const told = () => page.evaluate(() => window.told.splice(0));
  const first = { id: 1, tab: 1, origin: 'https://shop.example', password: true, update: false, ownerOnly: false, say: { saved: true } };

  await page.goto(base);
  await page.waitForFunction(() => window.up);
  await page.locator('.agent-browser[data-ready]').waitFor();
  await page.evaluate(() => window.run('running'));
  assert.equal(await over.isVisible(), false);

  // In both places, with the website's name, what is kept and where to remove it.
  await offer(first);
  for (const card of [over, inChat]) {
    await card.getByText('Save this sign-in for shop.example?').waitFor();
    const text = await card.innerText();
    for (const part of ['when you close the app', 'encrypted: your user name, your password', 'kept up to date', 'Used only at shop.example, by your agents', 'Signed-in sites']) assert.ok(text.includes(part), part);
    assert.equal(await button(card, 'Close').isVisible(), false);
  }
  await shot('offer');
  const box = await over.boundingBox();
  const stage = await page.locator('.agent-browser-stage').boundingBox();
  assert.ok(box.x >= stage.x && box.x + box.width <= stage.x + stage.width + 1, 'it stays over the website');
  for (const card of [over, inChat]) for (const name of ['Save', 'Not now']) {
    const it = button(card, name);
    await it.scrollIntoViewIfNeeded();
    const { height } = await it.boundingBox();
    assert.ok(!phone || height >= 44, `${name} is ${height} high`);
    assert.ok(await it.evaluate((node) => { const at = node.getBoundingClientRect(); return node.contains(document.elementFromPoint(at.x + at.width / 2, at.y + at.height / 2)); }), name + ' can be pressed');
  }

  // Save over the website: one answer, said there, and it goes by itself.
  await press(button(over, 'Save'));
  await over.getByText('Saved for shop.example.').waitFor();
  assert.equal(await button(over, 'Save').isVisible(), false);
  assert.equal(await inChat.isVisible(), false);
  assert.deepEqual(await told(), [{ id: 1, yes: true }]);
  await gone();

  // In the chat: an answer that failed stays until it is closed.
  await offer({ ...first, id: 2, update: true, ownerOnly: true, password: false, say: { problem: 'Your saved passwords are <b>full</b>.' } });
  await inChat.getByText('Update the saved sign-in for shop.example?').waitFor();
  assert.match(await inChat.innerText(), /without your password.*by agents of this agent\u2019s owner and your own/s);
  await press(button(inChat, 'Update'));
  await inChat.getByText('Your saved passwords are <b>full</b>.').waitFor();
  await shot('failed');
  await press(button(inChat, 'Close'));
  await gone();
  await told();

  // Not now says nothing more.
  await offer({ ...first, id: 3 });
  await press(button(over, 'Not now'));
  await gone();
  assert.deepEqual(await told(), [{ id: 3, yes: false }]);

  // A press in the moment the card appears is no Save.
  await page.evaluate((card) => { window.offer(card); window.early = new Promise((done) => { const look = () => { const save = document.querySelector('.agent-browser-stage > .sign-in-card:not([hidden]) .btn-primary'); if (!save) { setTimeout(look, 5); return; } const was = save.disabled; save.click(); done(was); }; look(); }); }, { ...first, id: 8 });
  assert.equal(await page.evaluate(() => window.early), true);
  await page.waitForFunction(() => !document.querySelector('.agent-browser-stage > .sign-in-card .btn-primary').disabled);
  assert.deepEqual(await told(), []);

  // A tab of another chat: not in this one, and over the website only while that tab shows.
  await offer({ ...first, id: 4, tab: 2 });
  await page.waitForTimeout(300);
  assert.deepEqual([await over.isVisible(), await inChat.isVisible()], [false, false]);

  // A new card takes the place of an old one; none is left when the worker drops it.
  await offer({ ...first, id: 5 });
  await over.waitFor();
  await offer({ ...first, id: 6, origin: 'https://bank.example' });
  await over.getByText('Save this sign-in for bank.example?').waitFor();
  await offer();
  await gone();

  // The chat goes on with a card when its browser page was left meanwhile.
  await offer({ ...first, id: 7 });
  await over.waitFor();
  await page.evaluate(() => window.leave());
  await press(button(inChat, 'Save'));
  await inChat.getByText('Saved for shop.example.').waitFor();
  assert.deepEqual(await told(), [{ id: 7, yes: true }]);
  assert.deepEqual(errors, []);
  await context.close();
}
try {
  browser = await chromium.launch({ headless: true, executablePath: process.env.CHROMIUM_PATH, args: ['--no-sandbox'] });
  for (const phone of [false, true]) await check(phone);
  console.log('The card that offers to save a sign-in: ok');
} finally {
  await browser?.close();
  server.close();
}
