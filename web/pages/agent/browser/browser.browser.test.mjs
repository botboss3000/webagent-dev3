// Browser fixture: the Browser page of an agent inside the shell's own frame, with a stand-in for the
// browser's worker (the real engine is not in the source tree). Checks what the person sees and what
// reaches the worker: size, address bar, mouse, touch and typing, tabs, files, questions, leaving and
// coming back, one browser at a time, starting again, and the agent's calls (agent-link.js). SHOTS=<folder> keeps pictures.
import http from 'node:http';
import fs from 'node:fs/promises';
import path from 'node:path';
import assert from 'node:assert/strict';
const { chromium } = await import(process.env.PLAYWRIGHT_MODULE || 'playwright');
const root = path.resolve(new URL('../../../..', import.meta.url).pathname);
const WORKER = '/web/pages/agent/browser/worker.js';

// Paints grey, says what it was told on `log`, and answers commands; `say` in an address makes it post that.
const FAKE = `const post = (type, data = {}) => self.postMessage({ type, ...data });
let state = { url: 'about:blank', title: '', back: false, forward: false, loading: false, tabs: [{ id: 1, title: '', active: true }] };
self.onmessage = ({ data }) => {
  new BroadcastChannel('told').postMessage(data.type === 'start' ? { ...data, canvas: null } : data);
  if (data.type === 'start') {
    const paper = data.canvas.getContext('2d'); paper.fillStyle = '#ddd'; paper.fillRect(0, 0, 9999, 9999);
    if (data.agent === 'broken') return post('failed', { text: 'This server could not get the browser. Try again in a few minutes.' });
    // Like the real one, it takes a moment, in which the page gets its final size.
    setTimeout(() => { post('ready'); post('state', { state }); }, 500); return;
  }
  if (data.type === 'input') return;
  const { id, name, args } = data;
  if (name === 'open') {
    const say = new URL(args.url).searchParams.get('say');
    if (say) for (const message of JSON.parse(say)) post(message.type, message);
    state = { ...state, url: args.url, title: 'A page', back: true }; post('state', { state });
  }
  if (name === 'newTab') { state = { ...state, tabs: [{ id: 1, title: 'A page with a very long title that does not fit', active: false }, { id: 2, title: '', active: true }] }; post('state', { state }); }
  const { call, yes, agreed } = args || {};
  if (name === 'agent') return post('done', { id, value: call.ask_sites && !agreed.length ? { ask: { site: 'site.example', title: 'Let the agent use site.example?', text: '', yes: 'Allow', no: 'No' } }
    : call.args.ref === 1 && yes !== 'mark' ? { ask: { mark: 'mark', title: 'Press “Pay”?', text: 'On site.example.', yes: 'Allow once', no: 'No' } } : { output: { did: call.args.action } } });
  const value = { open: { ok: !args?.url?.includes('blocked'), reason: 'navigation-failed', problem: 'blocked' }, back: { ok: true }, save: { storage: { cookies: [] }, asChrome: [] }, file: { name: 'a.pdf', bytes: new Uint8Array([1, 2]) }, selection: 'marked text' }[name] ?? true;
  post('done', { id, value });
};`;

const index = await fs.readFile(root + '/web/index.html', 'utf8');
const styles = [...index.matchAll(/<link rel="stylesheet"[^>]+>/g)].map(([link]) => link).join('');
const PAGE = `<!doctype html><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1">${styles}
<body><div class="app"><div class="shell-body"><main id="content"><header class="content-head"><h1 id="page-title"></h1></header><div class="content-body" id="page-body"></div></main></div></div>
<script type="module" src="/boot.js"></script>`;
const BOOT = `import { render } from '/web/pages/agent/page.js';
import { linkAgentBrowser } from '/web/pages/agent/browser/agent-link.js';
const agents = ['one', 'two', 'broken'].map((id) => ({ id, name: id, canManage: id === 'one', browserControl: true }));
linkAgentBrowser({ userId: 'u', agents: () => agents });
const chat = document.body.appendChild(document.createElement('div'));
window.run = (agent, status) => {
  chat.dispatchEvent(new CustomEvent('chat:session', { bubbles: true, detail: { session: { id: 's', agent_id: agent } } }));
  chat.dispatchEvent(new CustomEvent('chat:runs', { bubbles: true, detail: { runs: [{ status }] } }));
};
window.told = [];
new BroadcastChannel('told').onmessage = ({ data }) => window.told.push(data);
window.leave = () => document.getElementById('page-body').replaceChildren();
window.go = (id) => { window.leave(); render(document.getElementById('page-body'), { route: '/agents/' + id + '/browser', me: { user_id: 'u' }, agents }); };
window.go('one');`;
const types = { '.css': 'text/css', '.json': 'application/json', '.js': 'text/javascript', '.svg': 'image/svg+xml' };
// The app's side of the agent's calls: `work` gives what waits for the asking agent.
const work = { waiting: [], asked: [], results: [], stopped: false };
async function answerWork(step, req) {
  const parts = [];
  for await (const part of req) parts.push(part);
  const agent = req.headers['x-browser-agent'];
  const body = JSON.parse(Buffer.concat(parts));
  if (step === 'ack') return work.stopped ? 409 : 200;
  if (step === 'result') { work.results.push(body); return 200; }
  work.asked.push(agent);
  if (work.off) return { off: true };
  await new Promise((done) => { setTimeout(done, 100); });
  const at = work.waiting.findIndex((call) => call.agent === agent);
  return { call: at < 0 ? null : work.waiting.splice(at, 1)[0] };
}
const server = http.createServer(async (req, res) => {
  const { pathname } = new URL(req.url, 'http://localhost');
  if (pathname === '/api/v3/auth/me') { res.end('{"csrf_token":"t"}'); return; }
  if (pathname.startsWith('/api/v3/browser/page/work')) {
    const answer = await answerWork(path.basename(pathname), req);
    res.statusCode = Number(answer) || 200;
    res.end(JSON.stringify(answer));
    return;
  }
  const made = { '/': ['text/html', PAGE], '/boot.js': [types['.js'], BOOT], [WORKER]: [types['.js'], FAKE] }[pathname];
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
const saying = (...messages) => 'https://site.example/?say=' + encodeURIComponent(JSON.stringify(messages));

let browser;
try {
  browser = await chromium.launch({ headless: true, executablePath: process.env.CHROMIUM_PATH, args: ['--no-sandbox'] });
  for (const phone of [false, true]) {
    const context = await browser.newContext(phone
      ? { viewport: { width: 360, height: 740 }, hasTouch: true, isMobile: true, colorScheme: 'light' }
      : { viewport: { width: 1280, height: 800 }, colorScheme: 'dark' });
    const page = await context.newPage();
    const errors = [];
    page.on('pageerror', (error) => errors.push(error.message));
    const told = (test) => page.waitForFunction(test, null, { timeout: 5000 });
    const says = (text) => page.getByRole('status').filter({ hasText: text }).waitFor();
    const address = page.getByLabel('Address');
    const visit = async (text) => { await address.fill(text); await address.press('Enter'); };
    const shot = (name) => process.env.SHOTS && page.screenshot({ path: `${process.env.SHOTS}/browser-${phone ? 'phone' : 'desktop'}-${name}.png` });
    const ready = () => page.locator('.agent-browser[data-ready]').waitFor();

    await page.goto(base);
    await ready();
    // The size is sent once more when the browser is ready: the page may have changed meanwhile.
    await told(() => {
      const { width, height } = document.querySelector('.agent-browser-stage').getBoundingClientRect();
      const sent = window.told.filter((item) => item.name === 'size').at(-1)?.args;
      return sent && Math.abs(sent.width - width) < 1 && Math.abs(sent.height - height) < 1;
    });
    await visit('site.example');
    await told(() => window.told.some((item) => item.name === 'open' && item.args.url === 'https://site.example'));
    await visit('two words');
    await told(() => window.told.some((item) => item.name === 'open' && item.args.url.endsWith('?q=two%20words')));

    // The browser fills the page, which itself does not scroll, in either direction.
    const room = await page.evaluate(() => {
      const body = document.getElementById('page-body');
      const box = document.querySelector('.agent-browser canvas').getBoundingClientRect();
      return { over: body.scrollHeight - body.clientHeight, wide: document.documentElement.scrollWidth - innerWidth, width: box.width, height: box.height, address: document.querySelector('.agent-browser-bar input').offsetWidth };
    });
    assert.ok(room.over <= 0 && room.wide <= 0, JSON.stringify(room));
    assert.ok(room.width > (phone ? 300 : 1100) && room.height > (phone ? 480 : 560), JSON.stringify(room));
    assert.ok(room.address >= 130, JSON.stringify(room));
    await shot('page');

    // A press lands where the person pressed, and what they type then goes to the website.
    const box = await page.locator('.agent-browser canvas').boundingBox();
    if (phone) await page.touchscreen.tap(box.x + 50, box.y + 60); else await page.mouse.click(box.x + 50, box.y + 60);
    await told(() => window.told.some((item) => item.tag === 'pointer-up' && Math.abs(item.val.x - 50) < 2 && Math.abs(item.val.y - 60) < 2));
    await page.keyboard.type('hé');
    await page.keyboard.press('Enter');
    await told(() => ['h', 'é', 'Enter'].every((key) => window.told.some((item) => item.tag === 'key-down' && item.val.key === key)));
    if (!phone) {
      await page.mouse.wheel(0, 120);
      await told(() => window.told.some((item) => item.tag === 'wheel' && item.val.deltaY === 120));
    }

    // A browser that broke starts again by itself and says so.
    const before = await page.evaluate(() => window.told.filter((item) => item.type === 'start').length);
    await visit(saying({ type: 'broken' }));
    await says('the browser was restarted');
    assert.equal(await page.evaluate(() => window.told.filter((item) => item.type === 'start').length), before + 1);

    // Problems, tabs and files.
    await visit('https://blocked.example');
    await says('This address can’t be opened here.');
    await page.getByLabel('New tab', { exact: true }).click();
    const tabs = page.locator('.agent-browser-tab');
    await tabs.nth(1).waitFor();
    assert.equal(await tabs.nth(1).getByRole('button').first().getAttribute('aria-pressed'), 'true');
    await visit(saying({ type: 'file', file: { id: 7, name: '<b>a</b>.pdf', size: 2_500_000, site: 'site.example' } }));
    const file = page.locator('.agent-browser-files .list-row');
    assert.match(await file.textContent(), /<b>a<\/b>\.pdf.*2\.5 MB from site\.example/);
    await shot('tabs-file');
    const download = page.waitForEvent('download');
    await file.getByRole('button', { name: /^Save/ }).click();
    assert.equal((await download).suggestedFilename(), 'a.pdf');
    await file.waitFor({ state: 'detached' });

    // A question gets the person's Yes only from the person.
    const question = { type: 'dialog', tab: 1, kind: 'confirm', message: 'Delete it?', again: true };
    await visit(saying(question));
    await page.getByRole('dialog').getByRole('button', { name: 'No' }).click();
    await visit(saying({ ...question, message: 'Really?' }));
    await page.getByRole('dialog').getByRole('button', { name: 'Yes' }).click();
    await told(() => window.told.some((item) => item.name === 'answerYes' && item.args.message === 'Really?'));
    assert.equal(await page.evaluate(() => window.told.filter((item) => item.name === 'answerYes').length), 1);

    // It goes on while the person is elsewhere; another agent's browser takes its place.
    const starts = () => page.evaluate(() => window.told.filter((item) => item.type === 'start').map((item) => item.agent));
    await page.evaluate(() => window.leave());
    await page.evaluate(() => window.go('one'));
    await tabs.first().waitFor();
    assert.deepEqual(await starts(), ['one', 'one'], 'not started again');
    await page.evaluate(() => window.go('two'));
    await told(() => window.told.some((item) => item.agent === 'two'));
    await ready();
    assert.equal(await page.locator('.agent-browser').count(), 1);
    assert.ok(await page.evaluate(() => window.told.some((item) => item.name === 'save')), 'kept before it stopped');
    await page.evaluate(() => window.go('one'));
    await told(() => window.told.filter((item) => item.agent === 'one').length === 3);
    assert.ok(await page.evaluate(() => window.told.findLast((item) => item.type === 'start').saved?.storage), 'cookies come back');

    // Clearing starts afresh, without them.
    await ready();
    await page.getByRole('button', { name: 'Clear browsing data' }).click();
    await page.getByRole('dialog').getByRole('button', { name: 'Clear', exact: true }).click();
    await told(() => window.told.filter((item) => item.agent === 'one').length === 4);
    assert.equal(await page.evaluate(() => window.told.findLast((item) => item.type === 'start').saved?.storage), undefined);

    // The agent's calls run in the same browser while a chat has a live run, with the page closed too.
    const result = async () => { for (let i = 0; i < 100 && !work.results.length; i++) await page.waitForTimeout(50); return work.results.shift(); };
    const card = page.getByRole('dialog');
    const call = (args, more = {}) => { work.waiting.push({ id: 'c' + Math.random(), agent: 'one', session: 's', args, sites: ['site.example'], blocked: [], ask_sites: false, ...more }); };
    await ready();
    await page.evaluate(() => window.leave());
    await page.waitForTimeout(300);
    work.asked.length = 0;
    await page.waitForTimeout(300);
    assert.deepEqual(work.asked, [], 'nothing is asked for without a run');
    await page.evaluate(() => window.run('one', 'running'));
    call({ action: 'read' });
    assert.deepEqual((await result()).output, { did: 'read' });
    call({ action: 'click', ref: 1 });
    await card.getByText('Press “Pay”?').waitFor();
    await shot('agent-asks');
    await card.getByRole('button', { name: 'No' }).click();
    assert.match((await result()).error, /did not allow/);
    call({ action: 'click', ref: 1 });
    await card.getByRole('button', { name: 'Allow once' }).click();
    assert.deepEqual((await result()).output, { did: 'click' });
    // A run stopped while the person thought about it: nothing more happens.
    const pressed = () => page.evaluate(() => window.told.filter((item) => item.args?.yes === 'mark').length);
    const presses = await pressed();
    call({ action: 'click', ref: 1 });
    await card.waitFor();
    work.stopped = true;
    await card.getByRole('button', { name: 'Allow once' }).click();
    await page.waitForTimeout(400);
    work.stopped = false;
    assert.deepEqual([await pressed(), work.results.length], [presses, 0]);
    // On somebody else's agent each website is agreed to once, and kept.
    call({ action: 'navigate' }, { ask_sites: true });
    await card.getByRole('button', { name: 'Allow', exact: true }).click();
    assert.deepEqual((await result()).output, { did: 'navigate' });
    call({ action: 'navigate' }, { ask_sites: true });
    assert.deepEqual((await result()).output, { did: 'navigate' });
    assert.equal(await card.count(), 0);
    // Another agent's call does not close the browser the person is looking at.
    await page.evaluate(() => window.go('one'));
    await page.locator('.agent-browser').waitFor();
    await page.evaluate(() => { window.run('one', 'completed'); window.run('two', 'running'); });
    await page.waitForTimeout(300);
    call({ action: 'read' }, { agent: 'two' });
    assert.match((await result()).error, /browser of another agent/);
    // An agent with another browser is not asked for again until its next run.
    work.off = true;
    await page.waitForTimeout(400);
    work.asked.length = 0;
    await page.waitForTimeout(500);
    assert.deepEqual(work.asked, []);
    work.off = false;
    await page.evaluate(() => window.run('two', 'completed'));

    // A browser that cannot start says why and can be tried again.
    await page.evaluate(() => window.go('broken'));
    await says('This server could not get the browser.');
    await shot('failed');
    await page.getByRole('button', { name: 'Try again' }).click();
    await told(() => window.told.filter((item) => item.agent === 'broken').length === 2);
    assert.deepEqual(errors, []);
    await context.close();
  }
  console.log('Browser page: ok');
} finally {
  await browser?.close();
  server.close();
}
