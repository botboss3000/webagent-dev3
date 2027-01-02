// Browser fixture: the Browser page of an agent inside the shell's own frame, with a stand-in for the
// browser's worker (the real engine is not in the source tree). Checks what the person sees and what
// reaches the worker: size, address bar, mouse, touch and typing, tabs, files, questions, leaving and
// coming back, an agent kept to its sites, one browser at a time, starting again, a link to the page, the app restarting, and the agent's calls (agent-link.js). SHOTS=<folder> keeps pictures, VIEW=phone or VIEW=desktop runs one of the two.
import http from 'node:http';
import fs from 'node:fs/promises';
import path from 'node:path';
import assert from 'node:assert/strict';
const { chromium } = await import(process.env.PLAYWRIGHT_MODULE || 'playwright');
const root = path.resolve(new URL('../../../..', import.meta.url).pathname);
const WORKER = '/web/pages/agent/browser/worker.js';

// Paints grey, says what it was told on `log`, and answers commands; `say` in an address makes it post that.
const FAKE = `const post = (type, data = {}) => self.postMessage({ type, ...data });
let state = { url: 'about:blank', title: '', back: false, forward: false, loading: false, unopened: false, tabs: [{ id: 1, chat: '', title: '', active: true }] };
const keep = (ok) => post('tabs', { tabs: [{ id: 1, chat: '', url: state.url, ok, active: true }] });
self.onmessage = ({ data }) => {
  new BroadcastChannel('told').postMessage(data.type === 'start' ? { ...data, canvas: null } : data);
  if (data.type === 'start') {
    const paper = data.canvas.getContext('2d'); paper.fillStyle = '#ddd'; paper.fillRect(0, 0, 9999, 9999);
    const asked = data.agent === 'broken' && new XMLHttpRequest();
    if (asked) { asked.open('GET', '/mended', false); asked.send(); }
    if (asked && asked.responseText !== 'true') return post('failed', { text: 'This server could not get the browser. Try again in a few minutes.' });
    // Like the real one, it takes a moment, in which the page gets its final size.
    const [kept] = data.tabs;
    if (kept) state = { ...state, url: kept.url, unopened: !(kept.ok && data.reopen) };
    setTimeout(() => { post('ready'); post('state', { state }); }, 500); return;
  }
  if (data.type === 'input') return;
  if (data.name === 'newTab' && data.args?.url) { state = { ...state, url: data.args.url, title: 'A page' }; post('state', { state }); return post('done', { id: data.id, value: { ok: true } }); }
  const { id, name, args } = data;
  if (self.stuck) return;
  // A page that takes the worker for itself: it said what it began, and answers nothing any more.
  if (name === 'agent' && args.call.args.url?.endsWith('/stuck')) { self.stuck = true; post('at', { doing: 'draw' }); return; }
  // A slow page: for a while the worker answers nothing, but it goes from step to step.
  if (self.late) return self.late.push(data);
  if (name === 'agent' && args.call.args.url?.endsWith('/steps')) {
    self.late = []; let doing = ''; const steps = setInterval(() => post('at', { doing: doing = doing ? '' : 'page' }), 50);
    return setTimeout(() => { clearInterval(steps); const { late } = self; self.late = null; post('done', { id, value: { output: { did: 'open' } } }); for (const item of late) self.onmessage({ data: item }); }, 2000);
  }
  if (args?.url?.includes('/slow')) { state = { ...state, url: args.url, loading: true }; post('state', { state }); keep(false); state = { ...state, loading: false }; return post('done', { id, value: { ok: true } }); }
  if (name === 'visit' && args.url.includes('taken-away')) return post('done', { id, value: { ok: false, problem: { reason: 'not_allowed', site: 'taken-away.example' } } });
  if (name === 'open' || name === 'visit') {
    const say = new URL(args.url).searchParams.get('say');
    if (say && name === 'open') for (const message of JSON.parse(say)) if (message.later) setTimeout(() => post(message.type, message), 300); else post(message.type, message);
    state = { ...state, url: args.url, title: 'A page', back: true, unopened: false }; post('state', { state }); if (!args.url.endsWith('/closed')) keep(true); else post('tabs', { tabs: [] });
  }
  if (name === 'newTab') { state = { ...state, tabs: [{ id: 1, title: 'A page with a very long title that does not fit', active: false }, { id: 2, title: '', active: true }].map((tab) => ({ chat: '', ...tab })) }; post('state', { state }); }
  if (name === 'chat' && args.id === 'c1' || name === 'group') {
    const its = args.id ?? args.chat;
    state = { ...state, tabs: [{ id: 1, chat: '', title: 'Mine' }, { id: 2, chat: 'c1', title: 'First' }, { id: 3, chat: 'c1', title: 'Second' }, { id: 4, chat: 'c2', title: 'Other' }].map((tab) => ({ ...tab, active: tab.id === { '': 1, c1: 2, c2: 4 }[its] })) };
    post('state', { state });
  }
  const { call, yes, agreed } = args || {};
  if (call?.args.url?.endsWith('/many')) {
    state = { ...state, tabs: [{ id: 1, chat: '', title: 'Mine', active: false }, ...Array.from({ length: 12 }, (_, n) => ({ id: n + 2, chat: 's', title: 'Page ' + n, active: n === 11 }))] };
    post('state', { state });
  }
  if (name === 'agent') return post('done', { id, value: call.ask_sites && !agreed.length ? { ask: { site: 'site.example', title: 'Let the agent use site.example?', text: '', yes: 'Allow', no: 'No' } }
    : call.args.ref === 3 && !yes ? { output: { did: 'click' }, ask: { mark: 'question', title: 'The website asks', text: 'Sure?', yes: 'Yes', no: 'No' } }
    : call.args.ref === 1 && yes !== 'mark' ? { ask: { mark: 'mark', title: 'Press “Pay”?', text: 'On site.example.', yes: 'Allow once', no: 'No' } } : { output: { did: call.args.action, ...(call.args.url ? { url: call.args.url, tab: 2 } : {}) } } });
  const value = { open: { ok: !args?.url?.includes('blocked'), reason: 'navigation-failed', problem: 'blocked' }, back: { ok: true }, save: { storage: { cookies: [] }, asChrome: [] }, file: { name: 'a.pdf', bytes: new Uint8Array([1, 2]) }, selection: 'marked text' }[name] ?? true;
  post('done', { id, value });
};`;

const index = await fs.readFile(root + '/web/index.html', 'utf8');
const styles = [...index.matchAll(/<link rel="stylesheet"[^>]+>/g)].map(([link]) => link).join('');
const PAGE = `<!doctype html><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1">${styles}
<body><div class="app"><div class="shell-body"><main id="content"><header class="content-head"><h1 id="page-title"></h1></header><div class="content-body" id="page-body"></div></main></div></div>
<script type="module" src="/boot.js"></script>`;
const BOOT = `import { render } from '/web/pages/agent/page.js';
import { linkAgentBrowser } from '/web/pages/agent/browser/agent-link.js?v=1'; // stamped, as the shell loads it
const agents = ['one', 'two', 'broken', 'plain'].map((id) => ({ id, name: id, shortName: id === 'one' ? 'first' : '', canManage: id === 'one', browserControl: id !== 'plain' }));
linkAgentBrowser({ userId: 'u', agents: () => agents });
const chat = document.body.appendChild(document.createElement('div'));
window.chat = (agent, id) => chat.dispatchEvent(new CustomEvent('chat:session', { bubbles: true, detail: { session: { id, agent_id: agent } } }));
window.run = (agent, status) => {
  chat.dispatchEvent(new CustomEvent('chat:session', { bubbles: true, detail: { session: { id: 's', agent_id: agent } } }));
  chat.dispatchEvent(new CustomEvent('chat:runs', { bubbles: true, detail: { runs: [{ status }] } }));
};
window.told = [];
new BroadcastChannel('told').onmessage = ({ data }) => window.told.push(data);
window.leave = () => document.getElementById('page-body').replaceChildren();
window.go = (id) => { window.leave(); render(document.getElementById('page-body'), { route: '/agents/' + id + '/browser', me: { user_id: 'u' }, agents }); };
const named = location.pathname.split('/')[2] || 'one';
window.go(named === 'first' ? 'one' : named);`;
// The app without the agent's pages: only a chat.
const BARE = BOOT.split('\n').slice(1, -1).join('\n');
const types = { '.css': 'text/css', '.json': 'application/json', '.js': 'text/javascript', '.svg': 'image/svg+xml' };
// The app's side of the agent's calls: `work` gives what waits for the asking agent.
const work = { waiting: [], asked: [], results: [], stopped: false };
/** Where the person may go with the asking agent, and the chats it was asked for. */
const ANYWHERE = { unrestricted: true, sites: [], blocked: [] };
const rules = { now: ANYWHERE, asked: [], off: false };
let restarting = 0;
let mended = false;
async function answerWork(step, req) {
  const parts = [];
  for await (const part of req) parts.push(part);
  const agent = req.headers['x-browser-agent'];
  const body = JSON.parse(Buffer.concat(parts));
  if (step === 'ack' && work.busy) { work.busy--; return 500; }
  if (step === 'ack') return work.stopped ? 409 : 200;
  if (step === 'result' && work.down) { work.down--; return 502; }
  if (step === 'result') { work.results.push(body); return 200; }
  work.asked.push(agent);
  work.here = body;
  if (work.off) return { off: true };
  if (work.silent) { work.silent--; await new Promise(() => {}); }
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
  if (pathname === '/api/v3/browser/page/rules') {
    const parts = [];
    for await (const part of req) parts.push(part);
    rules.asked.push(JSON.parse(Buffer.concat(parts)).session);
    if (rules.off) res.statusCode = 500;
    res.end(JSON.stringify(rules.now));
    return;
  }
  if (pathname === '/api/v3/sessions') { res.end('{"sessions":[{"id":"c1","title":"Trip"},{"id":"c2","title":"Shoes"}]}'); return; }
  if (pathname === '/mended') { res.end(String(mended)); return; }
  if (restarting && pathname.endsWith('/agent/catalog.json')) { restarting--; res.statusCode = 502; res.end(); return; }
  const made = { '/': ['text/html', PAGE], '/agent/one/browser': ['text/html', PAGE], '/agent/first/browser': ['text/html', PAGE], '/agent/broken/browser': ['text/html', PAGE], '/bare': ['text/html', PAGE.replace('/boot.js', '/bare.js')], '/bare.js': [types['.js'], BARE], '/boot.js': [types['.js'], BOOT], [WORKER]: [types['.js'], FAKE] }[pathname];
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
  for (const phone of [false, true].filter((its) => !process.env.VIEW || (process.env.VIEW === 'phone') === its)) {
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
    await page.getByText('Nothing is open here.').waitFor();
    await shot('empty');
    // The size is sent once more when the browser is ready: the page may have changed meanwhile.
    await told(() => {
      const { width, height } = document.querySelector('.agent-browser-stage').getBoundingClientRect();
      const sent = window.told.filter((item) => item.name === 'size').at(-1)?.args;
      return sent && Math.abs(sent.width - width) < 1 && Math.abs(sent.height - height) < 1;
    });
    await visit('site.example');
    await page.getByText('Nothing is open here.').waitFor({ state: 'hidden' });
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
    assert.ok(room.width >= (phone ? 360 : 1100) && room.height > (phone ? 480 : 560), JSON.stringify(room));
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
    await visit(saying({ type: 'broken', text: 'unreachable' }));
    await says('The browser itself failed (unreachable), so the browser was restarted.');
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
    assert.deepEqual([work.here.chats, work.here.visible], [['s'], true], 'says which chat is open here');
    // The connection is lost without a word: the page asks again when it is back, and a result waits for the app.
    work.silent = 1;
    while (work.silent) await page.waitForTimeout(50);
    work.down = 1;
    call({ action: 'read' });
    await page.waitForTimeout(300);
    assert.equal(work.waiting.length, 1, 'nobody takes it');
    await page.evaluate(() => window.dispatchEvent(new Event('online')));
    for (let i = 0; i < 160 && !work.results.length; i++) await page.waitForTimeout(100);
    assert.deepEqual([(await result())?.output, work.down], [{ did: 'read' }, 0]);
    // The server fails for a moment while the page takes a call (issue 985): it is asked again, and the call done once.
    work.busy = 2;
    call({ action: 'read' });
    assert.deepEqual([(await result())?.output, work.busy], [{ did: 'read' }, 0]);
    // An opened page comes with a link; pressed here it leads to the page in this window.
    call({ action: 'open', url: 'https://site.example/news' });
    assert.equal((await result()).output.page_link, undefined, 'the server adds it');
    const link = base + '/agent/one/browser?pageChat=s&pageTab=2&page=https%3A%2F%2Fsite.example%2Fnews';
    await page.evaluate((href) => {
      const a = Object.assign(document.createElement('a'), { href, target: '_blank', textContent: 'See it', id: 'see' });
      a.style.cssText = 'position:fixed;top:0;left:0;z-index:9999';
      document.body.append(a);
    }, link);
    await page.locator('#see').click();
    assert.equal(await page.evaluate(() => location.hash), '#/agents/one/browser');
    await page.evaluate(() => window.go('one'));
    await told(() => window.told.some((item) => item.name === 'visit' && item.args.url === 'https://site.example/news' && item.args.chat === 's' && item.args.tab === 2));
    // Pressed again with the page shown, it needs no other route.
    const visits = () => page.evaluate(() => window.told.filter((item) => item.name === 'visit').length);
    const seen = await visits();
    await page.locator('#see').click();
    await page.waitForTimeout(300);
    assert.equal(await visits(), seen + 1);
    assert.equal(context.pages().length, 1, 'no other window');
    await page.evaluate(() => { document.getElementById('see').remove(); window.leave(); });
    call({ action: 'click', ref: 1 });
    await card.getByText('Press “Pay”?').waitFor();
    await shot('agent-asks');
    await card.getByRole('button', { name: 'No' }).click();
    assert.match((await result()).error, /did not allow/);
    call({ action: 'click', ref: 1 });
    await card.getByRole('button', { name: 'Allow once' }).click();
    assert.equal((await result()).output.did, 'click');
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
    // The app can't be reached after the person allowed it: not pressed, and the agent hears so.
    call({ action: 'click', ref: 1 });
    await card.waitFor();
    work.busy = 5;
    await card.getByRole('button', { name: 'Allow once' }).click();
    await page.waitForTimeout(4500);
    const away = await result();
    assert.match(away.error, /could not be reached/);
    assert.deepEqual([away.started, away.kind, work.busy, await pressed()], [false, 'page_failed', 0, presses]);
    // The same after a website's own question: the press before it was done, and the agent hears that.
    call({ action: 'click', ref: 3 });
    await card.getByText('The website asks').waitFor();
    work.busy = 5;
    await card.getByRole('button', { name: 'Yes', exact: true }).click();
    await page.waitForTimeout(4500);
    assert.deepEqual([(await result()).output, work.busy], [{ did: 'click' }, 0]);
    // On somebody else's agent each website is agreed to once, and kept.
    call({ action: 'navigate' }, { ask_sites: true });
    await card.getByRole('button', { name: 'Allow', exact: true }).click();
    assert.equal((await result()).output.did, 'navigate');
    call({ action: 'navigate' }, { ask_sites: true });
    assert.equal((await result()).output.did, 'navigate');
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

    // The app restarts while the page opens, and the page that was open comes back with it.
    await visit('https://site.example/kept');
    await page.waitForTimeout(300);
    restarting = 2;
    await page.goto(base);
    await page.getByText('The app is restarting.').waitFor();
    await ready();
    const last = () => page.evaluate(() => window.told.findLast((item) => item.type === 'start').tabs.map((item) => item.url));
    assert.deepEqual(await last(), ['https://site.example/kept']);
    // One that never finished loading waits for the person, and clearing forgets the tabs, even while the browser starts.
    const reopened = async () => { await page.goto(base); await ready(); await page.waitForTimeout(200); return last(); };
    const clearAll = async () => {
      await page.getByRole('button', { name: 'Clear browsing data' }).click();
      await page.getByRole('dialog').getByRole('button', { name: 'Clear', exact: true }).click();
      await told(() => window.told.filter((item) => item.type === 'start').length === 2);
      await ready();
      await page.waitForTimeout(400);
    };
    await page.waitForTimeout(300);
    assert.deepEqual(await reopened(), ['https://site.example/kept']);
    await page.goto(base);
    await page.getByRole('button', { name: 'Clear browsing data' }).waitFor();
    await clearAll();
    assert.deepEqual(await reopened(), []);
    await visit('https://site.example/kept');
    await page.waitForTimeout(300);
    assert.deepEqual(await reopened(), ['https://site.example/kept']);
    await page.waitForTimeout(300);
    // Leaving the page and coming back keeps it for the next reload too.
    await page.evaluate(() => { window.leave(); return window.go('one'); });
    await page.waitForTimeout(300);
    assert.deepEqual(await reopened(), ['https://site.example/kept']);
    await page.waitForTimeout(300);
    await clearAll();
    await visit('https://site.example/slow');
    await page.waitForTimeout(300);
    assert.deepEqual(await reopened(), ['https://site.example/slow']);
    await page.getByText('This page is not open yet. Press Reload').waitFor();
    await clearAll();
    // After a website broke the browser its tabs come back, but nothing opens by itself.
    await visit(saying({ type: 'tabs', tabs: [{ id: 1, chat: '', url: 'https://site.example/broke', ok: true, active: true }] }, { type: 'broken' }));
    await says('the browser was restarted');
    assert.deepEqual(await page.evaluate(() => { const { tabs, reopen } = window.told.findLast((item) => item.type === 'start'); return [tabs[0].url, reopen]; }), ['https://site.example/broke', false]);
    await page.getByText('This page is not open yet. Press Reload').waitFor();

    // Each app window has its own tabs; a new one starts with those of the window that changed last.
    await reopened();
    await clearAll();
    await visit('https://site.example/first');
    await page.waitForTimeout(300);
    const other = await context.newPage();
    other.on('pageerror', (error) => errors.push(error.message));
    const otherOpens = async () => {
      await other.goto(base);
      await other.locator('.agent-browser[data-ready]').waitFor();
      await other.waitForTimeout(300);
      return other.evaluate(() => window.told.findLast((item) => item.type === 'start').tabs.map((item) => item.url));
    };
    // Both windows hear both workers on `told`: only what this window's own start got is compared, right after it.
    assert.deepEqual(await otherOpens(), ['https://site.example/first']);
    await other.getByLabel('Address').fill('https://site.example/second');
    await other.getByLabel('Address').press('Enter');
    await other.waitForTimeout(400);
    assert.deepEqual(await reopened(), ['https://site.example/first']);
    assert.deepEqual(await otherOpens(), ['https://site.example/second']);
    // The other closes its last page: this one keeps its own, and the other stays empty.
    await other.getByLabel('Address').fill('https://site.example/closed');
    await other.getByLabel('Address').press('Enter');
    await other.waitForTimeout(400);
    assert.deepEqual(await reopened(), ['https://site.example/first']);
    await clearAll();
    assert.deepEqual([await reopened(), await otherOpens()], [[], []]);
    await other.close();

    // An agent without Browser Control: its chats load nothing of the browser.
    const bare = await context.newPage();
    const loaded = [];
    bare.on('request', (request) => loaded.push(new URL(request.url()).pathname));
    await bare.goto(base + '/bare');
    await bare.waitForFunction(() => window.chat);
    await bare.evaluate(() => window.chat('plain', 'p1'));
    await bare.waitForTimeout(300);
    assert.ok(!loaded.some((path) => path.endsWith('/browser/view.js')), 'plain');
    await bare.evaluate(() => window.chat('one', 'p1'));
    await bare.waitForTimeout(500);
    assert.ok(loaded.some((path) => path.endsWith('/browser/view.js')), 'one');
    await bare.close();

    // The tabs of the chat the person is in show; a menu leads to those of the others.
    await page.evaluate(() => window.chat('one', 'c1'));
    const names = () => page.locator('.agent-browser-tab > .btn:first-child').allTextContents();
    const whose = page.getByLabel('Whose tabs');
    await whose.waitFor();
    await page.waitForFunction(() => document.querySelector('.agent-browser-groups').textContent.includes('Trip'));
    assert.deepEqual(await names(), ['First', 'Second']);
    assert.deepEqual(await whose.locator('option').allTextContents(), ['Opened by you (1)', 'Trip (2)', 'Shoes (1)']);
    assert.ok(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth));
    await shot('groups');
    await whose.selectOption('c2', { force: true });
    await page.waitForFunction(() => document.querySelector('.agent-browser-tab')?.textContent === 'Other');
    await page.evaluate(() => window.chat('one', ''));
    // Many tabs drawn while the page was closed: the one that is active is in sight when it opens.
    await page.evaluate(() => window.leave());
    await page.evaluate(() => window.run('one', 'running'));
    call({ action: 'open', url: 'https://site.example/many' });
    await result();
    await page.evaluate(() => { window.run('one', 'completed'); return window.go('one'); });
    await page.waitForFunction(() => document.querySelectorAll('.agent-browser-tab').length === 12);
    await page.waitForTimeout(300);
    const row = await page.evaluate(() => {
      const box = (at) => document.querySelector(at).getBoundingClientRect();
      const [strip, tab, chat] = ['.agent-browser-strip', '.agent-browser-tab:has([aria-pressed="true"])', '.agent-browser-groups'].map(box);
      return { left: tab.left - strip.left, right: strip.right - tab.right, beside: strip.left - chat.right };
    });
    assert.ok(row.left > -1 && row.right > -1 && row.beside >= 0, JSON.stringify(row));
    await shot('many-tabs');

    // Two chats at once: the question of one does not hold up the other, and a second question waits its turn.
    await page.evaluate(() => { window.leave(); window.run('one', 'running'); });
    work.results.length = 0;
    call({ action: 'click', ref: 1 }, { session: 'c1', id: 'first' });
    await card.getByText('Asked in the chat “Trip”.').waitFor();
    call({ action: 'read' }, { session: 'c1', id: 'behind' });
    call({ action: 'read' }, { session: 'c2', id: 'free' });
    assert.equal((await result()).id, 'free');
    call({ action: 'click', ref: 1 }, { session: 'c2', id: 'second' });
    await page.waitForTimeout(600);
    assert.equal(await card.count(), 1);
    await card.getByRole('button', { name: 'Allow once' }).click();
    assert.deepEqual([(await result()).id, (await result()).id], ['first', 'behind']);
    await card.getByText('Asked in the chat “Shoes”.').waitFor();
    await card.getByRole('button', { name: 'Allow once' }).click();
    assert.equal((await result()).id, 'second');
    await page.evaluate(() => { window.run('one', 'completed'); return window.go('one'); });
    await ready();
    // Left while the app restarts: the other page is not touched.
    restarting = 3;
    await page.evaluate(() => { window.go('one'); window.leave(); document.getElementById('page-body').textContent = 'Another page'; });
    await page.waitForTimeout(2600);
    restarting = 0;
    assert.equal(await page.locator('#page-body').textContent(), 'Another page');
    // A window opened by a link shows the link's page.
    await page.goto(link);
    await told(() => window.told.some((item) => item.name === 'visit' && item.args.url === 'https://site.example/news' && item.args.chat === 's' && item.args.tab === 2));
    assert.equal(await page.evaluate(() => location.pathname + location.search), '/agent/one/browser', 'taken once');
    // The same with the agent's short name, as the address bar shows it.
    await page.goto(link.replace('/one/', '/first/').replace('news', 'named'));
    await told(() => window.told.some((item) => item.name === 'visit' && item.args.url === 'https://site.example/named' && item.args.tab === 2));

    // An agent kept to its sites: the bar offers them instead of taking an address.
    const sites = page.locator('button.agent-browser-place');
    const plain = page.locator('span.agent-browser-place');
    const plus = page.getByLabel('New tab', { exact: true });
    const change = async (next) => {
      rules.now = { unrestricted: false, sites: [], blocked: [], ...next };
      await page.evaluate(() => document.dispatchEvent(new CustomEvent('browser-sites-changed')));
    };
    const opens = (name, url) => page.waitForFunction(([name, url]) => window.told.some((item) => item.name === name && item.args.url === url), [name, url], { timeout: 5000 });
    await page.goto(base);
    await ready();
    await clearAll();
    await change({ sites: ['shop.example', '<b>news</b>.example', 'bad.example'], blocked: ['bad.example'] });
    await sites.waitFor();
    assert.equal(await address.isVisible(), false);
    assert.equal(await sites.textContent(), 'Choose a website');
    await page.getByText('Press “Choose a website” above.').waitFor();
    await shot('sites');
    const rows = page.getByRole('menuitem');
    await sites.click();
    await rows.first().waitFor();
    assert.deepEqual(await rows.allTextContents(), ['shop.example', '<b>news</b>.example'], 'a blocked one is not offered');
    if (phone) assert.ok(await rows.first().evaluate((row) => row.offsetHeight) >= 44);
    if (process.env.SHOTS) await page.waitForTimeout(400); // it blurs in
    await shot('sites-menu');
    await rows.first().click();
    await opens('open', 'https://shop.example');
    await page.waitForFunction(() => document.querySelector('button.agent-browser-place').textContent === 'https://shop.example');
    await plus.click();
    await rows.first().click();
    await opens('newTab', 'https://shop.example');
    // One site: its address is only text, and + opens it.
    await change({ sites: ['news.example'] });
    await plain.waitFor();
    assert.equal(await sites.isVisible(), false);
    await plus.click();
    await opens('newTab', 'https://news.example');
    await page.waitForFunction(() => document.querySelector('span.agent-browser-place').textContent === 'https://news.example');
    if (process.env.SHOTS) await page.waitForTimeout(400);
    await shot('one-site');
    assert.ok(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth));
    // The rules reach the worker, before anything opens at a start as well; another chat has its own.
    assert.deepEqual(await page.evaluate(() => window.told.findLast((item) => item.name === 'rules').args.rules.sites), ['news.example']);
    rules.asked.length = 0;
    await page.evaluate(() => window.chat('one', 'c2'));
    await page.waitForTimeout(300);
    assert.deepEqual(rules.asked, ['c2']);
    await change({});
    await page.goto(base);
    await ready();
    assert.deepEqual(await page.evaluate(() => window.told.find((item) => item.type === 'start').rules), { unrestricted: false, sites: [], blocked: [] });
    await clearAll();
    await page.getByText('No websites have been allowed for this agent yet.').waitFor();
    assert.equal(await plus.isDisabled(), true);
    await shot('no-sites');
    // Nothing opens when the app does not say where the person may go.
    rules.off = true;
    await page.goto(base);
    await says('The app did not say which websites this agent may open.');
    rules.off = false;
    rules.now = ANYWHERE;
    await page.getByRole('button', { name: 'Try again' }).click();
    await ready();
    assert.equal(await address.isVisible(), true);
    // A visit the worker stopped is told.
    await visit(saying({ type: 'stopped', later: true, problem: { reason: 'not_allowed', site: 'other.example' } }));
    await says('other.example is not one of this agent’s allowed sites');
    // The same for what a message was about: nothing is looked for on the page that stays.
    const about = (url) => page.evaluate((url) => document.dispatchEvent(new CustomEvent('agent-browser:point', { detail: { agentId: 'one', chat: 's', element: { url, tab: 1, role: 'button', name: 'Buy', persons_tab: true } } })), url);
    await page.evaluate(() => { location.hash = '#/agents/one/browser'; });
    await about('https://site.example/shop');
    await told(() => window.told.some((item) => item.name === 'find'));
    await page.evaluate(() => { window.told.length = 0; });
    await about('https://taken-away.example/shop');
    await says('taken-away.example is not one of this agent’s allowed sites');
    await page.waitForTimeout(300);
    assert.equal(await page.evaluate(() => window.told.some((item) => item.name === 'find')), false);

    // A browser that cannot start says why and can be tried again.
    await page.evaluate(() => window.go('broken'));
    await says('This server could not get the browser.');
    await shot('failed');
    await page.getByRole('button', { name: 'Try again' }).click();
    await told(() => window.told.filter((item) => item.agent === 'broken').length === 2);
    // A link whose browser could not start is shown when it does.
    await page.goto(base + '/agent/broken/browser?page=https%3A%2F%2Fsite.example%2Flate');
    await says('This server could not get the browser.');
    mended = true;
    await page.getByRole('button', { name: 'Try again' }).click();
    await told(() => window.told.some((item) => item.name === 'visit' && item.args.url.endsWith('/late')));
    // Clear can be what gets it going: Try again goes, and a link pressed then does not start it once more.
    mended = false;
    await page.goto(base);
    await page.evaluate(() => { window.location.hash = '#/agents/broken/browser'; return window.go('broken'); });
    await says('This server could not get the browser.');
    mended = true;
    await clearAll();
    assert.equal(await page.getByRole('button', { name: 'Try again' }).isVisible(), false);
    await page.evaluate(() => {
      const a = Object.assign(document.createElement('a'), { href: '/agent/broken/browser?page=https%3A%2F%2Fsite.example%2Fthen', target: '_blank' });
      document.body.append(a);
      a.click();
      a.remove();
    });
    await told(() => window.told.some((item) => item.name === 'visit' && item.args.url.endsWith('/then')));
    await page.waitForTimeout(300);
    assert.equal(await page.evaluate(() => window.told.filter((item) => item.type === 'start' && item.agent === 'broken').length), 2, 'not started again');
    mended = false;
    if (!phone) {
      // A website that keeps the browser busy is ended after 20 seconds; the person and the agent hear what it was doing.
      const busy = await context.newPage();
      busy.on('pageerror', (error) => errors.push(error.message));
      await busy.clock.install();
      await busy.goto(base);
      await busy.locator('.agent-browser[data-ready]').waitFor();
      work.results.length = 0;
      const finished = async (id) => {
        const got = () => work.results.find((item) => item.id === id);
        for (let step = 0; step < 20 && !got(); step++) { await busy.clock.fastForward(4000); await new Promise((done) => { setTimeout(done, 150); }); }
        return got();
      };
      // Answers that come together are handed to the engine one at a time, and what the app sent goes between them.
      const order = await busy.evaluate(async () => {
        const { createTurns } = await import('/web/pages/agent/browser/turns.js');
        const app = new MessageChannel(); const seen = [];
        app.port1.onmessage = () => seen.push('app');
        const get = createTurns().oneByOne(async (name) => { if (name === 'bad') throw new Error('no answer'); return name; });
        await Promise.all(['a', 'bad', 'c', 'd'].map((name) => get(name).catch((error) => error.message).then((answer) => {
          seen.push(answer);
          if (name === 'a') app.port2.postMessage(0);
        })));
        return seen;
      });
      assert.deepEqual(order.filter((item) => item !== 'app'), ['a', 'no answer', 'c', 'd']);
      assert.ok(order.includes('app') && order.indexOf('app') < order.indexOf('d'), order.join());
      // One that is only slow goes on: each step ends, however long they take together.
      work.waiting.push({ id: 'slow', agent: 'one', session: 's', args: { action: 'open', url: 'https://site.example/steps' }, sites: ['site.example'], blocked: [], ask_sites: false });
      await busy.waitForFunction(() => document.querySelector('.agent-browser')?.dataset.agent === 'working');
      assert.equal((await finished('slow'))?.error ?? '', '', 'a slow page was ended');
      for (const [id, args] of [['opens', { action: 'open', url: 'https://site.example/stuck' }], ['presses', { action: 'click', ref: 2, url: 'https://site.example/stuck' }]]) {
        work.waiting.push({ id, agent: 'one', session: 's', args, sites: ['site.example'], blocked: [], ask_sites: false });
        await busy.waitForFunction(() => document.querySelector('.agent-browser')?.dataset.agent === 'working');
        const got = await finished(id);
        assert.match(got?.error || '', /gave no answer for \d+ seconds; it was drawing the page for \d+ seconds, so the browser was restarted\./);
        assert.equal(Boolean(got.started), id === 'presses', 'only what was pressed or typed is uncertain');
        await busy.getByRole('status').filter({ hasText: 'it was drawing the page' }).waitFor();
      }
      await busy.close();
      work.results.length = 0;
    }
    assert.deepEqual(errors, []);
    await context.close();
  }
  console.log('Browser page: ok');
} finally {
  await browser?.close();
  server.close();
}
