// Browser fixture: who has control of a tab as the person sees it (overlay.js, agent-link.js, the chat's card), with the
// real rules (control.js) in a stand-in for the browser's worker. Checks the bar, the pointer and the outline, taking over
// and handing back by button and by message, the waiting call, "Your turn" and Point. SHOTS=<folder> keeps pictures.
import http from 'node:http';
import fs from 'node:fs/promises';
import path from 'node:path';
import assert from 'node:assert/strict';
const { chromium } = await import(process.env.PLAYWRIGHT_MODULE || 'playwright');
const root = path.resolve(new URL('../../../..', import.meta.url).pathname);

const FAKE = `import { createControl } from '/web/pages/agent/browser/control.js';
const post = (type, data = {}) => self.postMessage({ type, ...data });
const later = (ms) => new Promise((done) => setTimeout(done, ms));
let tabs = []; let on = false; let told = '';
const control = createControl({ tabs: () => tabs });
const tell = () => {
  const active = tabs[0];
  const state = { url: active.url, title: 'Shop', back: false, forward: false, loading: false, control: control.shown(active), tabs: [{ id: 1, chat: active.chat, title: 'Shop', active: true }] };
  if (JSON.stringify(state) === told) return;
  told = JSON.stringify(state);
  post('state', { state });
  const { id, chat, url, look } = active;
  post('tabs', { tabs: [{ id, chat, url, title: 'Shop', used: 5, seen: [], ok: true, active: true, run: { id: 'r1', at: 5 }, ...(active.control?.kind === 'person' ? { control: active.control, look } : {}) }] });
};
const commands = {
  async agent({ call, yes }) {
    const tab = tabs[0];
    control.called(call.session); control.heard(call.session, call.spoke); tab.look = call.look;
    const { action, box, text } = call.args;
    if (action === 'your_turn') { control.yourTurn(tab, text); tell(); return { output: { your_turn: true } }; }
    new BroadcastChannel('told').postMessage({ tab: call.args.tab ?? null });
    if (control.holds(tab)) return { held: { tab: 1, by: control.holder(tab) } };
    tell();
    const spot = box && { x: box.x + box.width / 2, y: box.y + box.height / 2 };
    post('act', { what: { caption: action === 'read' ? 'Reading the page' : 'Clicking <b>Buy</b>', box, spot } });
    if (call.args.risky && yes !== 'mark') return { ask: { mark: 'mark', title: 'Press “Pay”?', text: '', yes: 'Allow once', no: 'No' } };
    await later(call.args.ms ?? 300);
    if (spot) post('act', { what: { ripple: spot } });
    await later(200);
    return { output: { did: action } };
  },
  async freed({ ms }) { for (const until = Date.now() + ms; control.holds(tabs[0]) && Date.now() < until;) await later(50); return control.holder(tabs[0]); },
  takeOver() { control.stepIn(tabs[0], 'act'); }, handBack() { control.back(tabs[0]); },
  runs: ({ chats }) => control.runs(chats), sent: ({ chat }) => control.sent(chat), heard: ({ chat, message }) => control.heard(chat, message),
  screen: (args) => { on = args.on; new BroadcastChannel('told').postMessage({ screen: on }); },
  pointing: (args) => { tabs[0].pointing = args.on; },
  save: () => ({ storage: {}, asChrome: [] }), pictures: () => true,
};
self.onmessage = async ({ data }) => {
  if (data.type === 'start') {
    const paper = data.canvas.getContext('2d'); paper.fillStyle = '#eef'; paper.fillRect(0, 0, 9999, 9999);
    const [kept] = data.tabs;
    tabs = [{ id: 1, chat: kept?.chat ?? 's', url: 'https://shop.example/', refs: new Map(), pointing: false, look: kept?.look ?? null, control: kept?.control ?? null }];
    setTimeout(() => { post('ready'); tell(); setInterval(tell, 100); }, 200); return;
  }
  if (data.type === 'input') { if (data.tag === 'wheel') control.stepIn(tabs[0], 'scroll'); else if (data.tag.endsWith('-down') || data.tag === 'insert-text') control.stepIn(tabs[0], 'act'); tell(); return; }
  const value = await (commands[data.name]?.(data.args || {}) ?? { ok: true });
  tell(); post('done', { id: data.id, value });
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
window.send = (sessionId) => surface.dispatchEvent(new CustomEvent('chat:sent', { detail: { sessionId } }));
surface.dataset.session = 's';
surface.dispatchEvent(new CustomEvent('chat:session', { bubbles: true, detail: { session: { id: 's', agent_id: 'one' } } }));
window.seen = []; window.asked = []; new BroadcastChannel('told').onmessage = ({ data }) => ('tab' in data ? window.asked : window.seen).push(data.tab ?? data.screen ?? null);
const host = document.getElementById('page-body');
render(host, { route: '/agents/one/browser', me: { user_id: 'u' }, agents });
window.away = () => document.querySelector('.agent-browser').remove();
window.up = true;`;
const types = { '.css': 'text/css', '.json': 'application/json', '.js': 'text/javascript', '.svg': 'image/svg+xml' };
const work = { waiting: [], results: [], acks: 0, stopped: false, spoke: null };
const server = http.createServer(async (req, res) => {
  const { pathname } = new URL(req.url, 'http://localhost');
  if (pathname === '/api/v3/auth/me') { res.end('{"csrf_token":"t"}'); return; }
  if (pathname === '/api/v3/browser/page/rules') { res.end('{"unrestricted":true,"sites":[],"blocked":[]}'); return; }
  if (pathname.startsWith('/api/v3/browser/page/work')) {
    const parts = [];
    for await (const part of req) parts.push(part);
    const step = path.basename(pathname);
    if (step === 'result') { work.results.push(JSON.parse(Buffer.concat(parts))); res.end('{}'); return; }
    if (step === 'ack') { work.acks++; res.statusCode = work.stopped ? 409 : 200; res.end(JSON.stringify({ taken: true, spoke: work.spoke })); return; }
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
  const context = await browser.newContext({ ...(phone ? { viewport: { width: 390, height: 844 }, hasTouch: true, isMobile: true, colorScheme: 'light' } : { viewport: { width: 1280, height: 800 }, colorScheme: 'dark' }) });
  const page = await context.newPage();
  page.setDefaultTimeout(6000);
  const errors = [];
  page.on('pageerror', (error) => errors.push(error.message));
  const shot = (name) => process.env.SHOTS && page.screenshot({ path: `${process.env.SHOTS}/control-${phone ? 'phone' : 'desktop'}-${name}.png` });
  const press = (target) => (phone ? target.tap() : target.click());
  const bar = page.locator('.agent-browser-control');
  const says = (text) => bar.filter({ hasText: text }).waitFor();
  const look = { name: '<i>Ada</i>', accent: '#22aa55', background: '#102030' };
  let calls = 0;
  const call = (args) => { work.waiting.push({ id: 'c' + ++calls, session: 's', args, sites: ['*'], blocked: [], look, spoke: work.spoke }); };
  const result = async () => { for (let i = 0; i < 120 && !work.results.length; i++) await page.waitForTimeout(50); return work.results.shift(); };
  const middle = async (x = 30, y = 30) => { const box = await page.locator('.agent-browser canvas').boundingBox(); return [box.x + x, box.y + y]; };
  const touch = async () => { const at = await middle(); if (phone) await page.touchscreen.tap(...at); else await page.mouse.click(...at); };
  Object.assign(work, { waiting: [], results: [], acks: 0, stopped: false, spoke: null });
  const open = async () => { await page.goto(base); await page.waitForFunction(() => window.up); await page.locator('.agent-browser[data-ready]').waitFor(); };

  await open();
  // Nobody is at work: no bar, and a press takes nothing over.
  await touch();
  await page.waitForTimeout(300);
  assert.equal(await bar.isVisible(), false);

  // At work: the bar says what is done, the pointer and the outline are at the control.
  await page.evaluate(() => window.run('running'));
  const box = { x: 60, y: 80, width: 120, height: 40 };
  call({ action: 'click', box, ms: 900 });
  await says('Clicking <b>Buy</b>');
  await page.waitForTimeout(600);
  const at = await page.evaluate(() => {
    const stage = document.querySelector('.agent-browser-stage').getBoundingClientRect();
    const of = (name) => { const its = document.querySelector(name).getBoundingClientRect(); return { x: its.x - stage.x, y: its.y - stage.y, width: its.width, height: its.height }; };
    return { pointer: of('.agent-browser-pointer'), target: of('.agent-browser-target'), colour: getComputedStyle(document.querySelector('.agent-browser-target')).borderTopColor, wide: document.documentElement.scrollWidth - innerWidth };
  });
  assert.ok(Math.abs(at.pointer.x - 118) < 3 && Math.abs(at.pointer.y - 99) < 3, JSON.stringify(at));
  assert.ok(Math.abs(at.target.x - 58) < 3 && Math.abs(at.target.width - 126) < 2, JSON.stringify(at));
  assert.equal(at.colour, 'rgb(34, 170, 85)');
  assert.ok(at.wide <= 0);
  await shot('working');
  await page.locator('.agent-browser-ring').waitFor({ state: 'attached' });
  assert.deepEqual((await result()).output, { did: 'click' });
  await says('<i>Ada</i> is working here');
  assert.equal(await bar.locator('i, b').count(), 0, 'text is only text');
  assert.ok((await page.evaluate(() => window.seen)).includes(true));
  const button = await bar.getByRole('button', { name: 'Take over' }).boundingBox();
  assert.ok(!phone || button.height >= 44, JSON.stringify(button));

  // A control under the bar: the bar goes to the other edge.
  const stage = await page.locator('.agent-browser-stage').boundingBox();
  call({ action: 'click', box: { x: stage.width / 2 - 40, y: stage.height - 50, width: 80, height: 30 }, ms: 700 });
  await page.locator('.agent-browser-control.is-top').waitFor();
  await shot('top');
  await result();

  // The question about a risky control: it stays pointed out, and the bar is not over it.
  call({ action: 'click', box, risky: true });
  const dialog = page.getByRole('dialog');
  await dialog.getByText('Press “Pay”?').waitFor();
  await page.waitForTimeout(700);
  assert.equal(await page.locator('.agent-browser-target').isVisible(), true);
  await shot('question');
  await dialog.getByRole('button', { name: 'No' }).click();
  assert.match((await result()).error, /did not allow/);
  await page.locator('.agent-browser-target').waitFor({ state: 'hidden' });

  // Stepping in: the call waits, the card says so too, and the button there gives the tab back.
  await touch();
  await says('You have control. <i>Ada</i> waits.');
  const card = page.locator('.chat-browser-card');
  await card.getByText('You have control. <i>Ada</i> waits.').waitFor();
  assert.equal(await card.locator('i').count(), 0);
  call({ action: 'read' });
  await page.waitForTimeout(700);
  assert.equal(work.results.length, 0, 'it waits');
  await shot('person');
  await press(card.getByRole('button', { name: 'Hand back' }));
  assert.deepEqual((await result()).output, { did: 'read' });
  await card.getByText('You have control').waitFor({ state: 'hidden' });
  assert.equal(await page.evaluate(() => window.asked.at(-1)), 1, 'it stays with the tab it waited for');

  // The buttons of the bar, and a message in this chat or from another window.
  await press(bar.getByRole('button', { name: 'Take over' }));
  await says('You have control');
  await press(bar.getByRole('button', { name: 'Hand back' }));
  await says('is working here');
  await press(bar.getByRole('button', { name: 'Take over' }));
  await says('You have control');
  await page.evaluate(() => window.send('another'));
  await page.waitForTimeout(200);
  await says('You have control');
  await page.evaluate(() => window.send('s'));
  await says('is working here');
  await press(bar.getByRole('button', { name: 'Take over' }));
  await says('You have control');
  call({ action: 'read' });
  await page.waitForTimeout(1200);
  work.spoke = { seq: 4, age: 0 };
  assert.deepEqual((await result()).output, { did: 'read' }, 'a message from elsewhere');

  // Scrolling passes by itself.
  if (!phone) {
    await page.mouse.move(...await middle());
    await page.mouse.wheel(0, 100);
    await says('You are scrolling. <i>Ada</i> goes on in a moment.');
    const since = Date.now();
    call({ action: 'read' });
    assert.deepEqual((await result()).output, { did: 'read' });
    assert.ok(Date.now() - since > 3500, 'about five seconds');
  }

  // Nobody gives it back: after a minute the agent is told, and so is the next call, at once.
  await press(bar.getByRole('button', { name: 'Take over' }));
  await says('You have control');
  call({ action: 'click', ref: 1 });
  call({ action: 'read' });
  await page.waitForTimeout(600);
  await page.evaluate(() => { const now = Date.now; Date.now = () => now() + 60_000; });
  const over = await result();
  assert.match(over.error, /has control of this tab.*end your turn/);
  assert.equal(over.started, false);
  assert.match((await result()).error, /has control of this tab/);
  // The run is stopped while a call waits: nothing more is sent.
  call({ action: 'read' });
  await page.waitForTimeout(400);
  work.stopped = true;
  await page.waitForTimeout(3000);
  const { acks } = work;
  await page.waitForTimeout(2800);
  assert.deepEqual([work.acks, work.results.length], [acks, 0]);
  work.stopped = false;

  // The run is over and the app reloads: the person still has control, and may give it back.
  await page.evaluate(() => window.run('completed'));
  await page.waitForTimeout(400);
  await says('You have control');
  await open();
  await page.evaluate(() => window.run('completed'));
  await says('You have control. <i>Ada</i> waits.');
  await press(bar.getByRole('button', { name: 'Hand back' }));
  await bar.waitFor({ state: 'hidden' });

  // Another window starts with the same tabs, but the person has control of none there.
  await page.evaluate(() => window.run('running'));
  await press(bar.getByRole('button', { name: 'Take over' }));
  await says('You have control');
  await page.waitForTimeout(700);
  const other = await context.newPage();
  await other.goto(base);
  await other.locator('.agent-browser[data-ready]').waitFor();
  await other.waitForTimeout(500);
  assert.deepEqual([await other.locator('.agent-browser-control').isVisible(), await other.getByText('You have control').count()], [false, 0]);
  await other.close();
  await press(bar.getByRole('button', { name: 'Hand back' }));
  await says('is working here');

  // "Your turn": the agent's line at the website and in the chat.
  await page.evaluate(() => window.run('running'));
  call({ action: 'your_turn', text: 'Type the code from your phone <b>here</b>, then send a message in this chat so that the agent can go on' });
  await result();
  await says('Your turn: Type the code from your phone <b>here</b>');
  await card.getByText('Your turn: Type the code').waitFor();
  const size = await bar.evaluate((node) => { const its = node.getBoundingClientRect(); const all = node.parentElement.getBoundingClientRect(); return { left: its.left - all.left, right: all.right - its.right }; });
  assert.ok(size.left >= 4 && size.right >= 4, JSON.stringify(size));
  await shot('your-turn');
  await page.evaluate(() => window.send('s'));
  await says('is working here');

  // Point holds the tab; its box and the bar are never there together.
  const point = page.getByRole('button', { name: 'Point at something' });
  await press(point);
  await page.waitForFunction(() => document.querySelector('.agent-browser').hasAttribute('data-pointing'));
  assert.equal(await bar.isVisible(), false);
  call({ action: 'read' });
  await page.waitForTimeout(600);
  assert.equal(work.results.length, 0);
  await press(point);
  assert.deepEqual((await result()).output, { did: 'read' });

  // Out of sight nothing takes its time, and Point left on holds nobody up.
  await press(point);
  await page.waitForFunction(() => document.querySelector('.agent-browser').hasAttribute('data-pointing'));
  await page.evaluate(() => window.away());
  await page.waitForFunction(() => window.seen.at(-1) === false);
  call({ action: 'read' });
  assert.deepEqual((await result()).output, { did: 'read' });
  assert.deepEqual(errors, []);
  await context.close();
}
try {
  browser = await chromium.launch({ headless: true, executablePath: process.env.CHROMIUM_PATH, args: ['--no-sandbox'] });
  for (const phone of [false, true]) await check(phone);
  console.log('Who has control: ok');
} finally {
  await browser?.close();
  server.close();
}
