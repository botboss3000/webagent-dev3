// Browser fixture: the run-activity control's suggestions above the composer. Runs the real
// connectSession against a stub server in Chromium and proves:
//   - a finished run's suggestions show as soon as the session row says its status is saved, not
//     at the next idle poll;
//   - a click sends exactly the chip's text and leaves the unsent draft in the composer;
//   - a failed run offers the fixed prompts, and a reader who cannot send is offered none;
//   - on a phone the chips stay on one line that scrolls sideways; on a desktop they wrap.
import test from 'node:test';
import assert from 'node:assert/strict';
import { createServer } from 'node:http';
import { readFile } from 'node:fs/promises';
import { fileURLToPath } from 'node:url';
import path from 'node:path';

const ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..', '..', '..');
const TYPES = { '.css': 'text/css', '.js': 'text/javascript; charset=utf-8', '.json': 'application/json' };

const PAGE = `<!doctype html><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1">
<link rel="stylesheet" href="/web/shell/tokens.css"><link rel="stylesheet" href="/web/chat/composer/composer.css"><link rel="stylesheet" href="/web/chat/composer-above.css">
<body style="margin:0"><div id="surface"><div id="chat-messages"></div><div id="composer"><div class="composer-zones"><div class="composer-zone composer-zone-above">
<div class="composer-zone-row" data-align="center" id="row"></div></div></div><textarea class="composer-input"></textarea></div></div>
<script type="module">
import { connectSession } from '/web/chat/session/session.js';
import { create } from '/web/chat/controls/run-activity/run-activity.js';
const surface = document.querySelector('#surface');
document.querySelector('#row').append(create({}));
for (const name of ['showTranscript', 'showStatus', 'addMessage', 'setRepeatSimilarity']) surface.querySelector('#chat-messages')[name] = () => {};
window.sent = [];
window.state = { runs: [], access: {} };
const request = async (url, method = 'GET', body) => {
  if (url === '/auth/me') return { user_id: 'u1' };
  if (url.startsWith('/sessions?')) return { sessions: [] };
  if (method === 'GET' && url.startsWith('/sessions/') && url.includes('?')) {
    return { session: { id: 's1' }, messages: [], runs: state.runs, access: state.access, last_seq: 0 };
  }
  if (method === 'POST' && url === '/sessions/s1/messages') sent.push(body.text);
  return {};
};
const listeners = {};
const stream = { addEventListener: (name, run) => { listeners[name] = run; }, removeEventListener() {}, close() {} };
window.rowSaved = (row) => listeners.session_updated({ data: JSON.stringify({ session: { id: 's1', ...row } }) });
let disconnect = () => {};
window.openSession = async () => {
  disconnect();
  disconnect = await connectSession(surface, 'a', { id: 's1', agent_id: 'a' }, { request, me: { user_id: 'u1' }, connect: false, createStream: () => stream });
};
window.ready = true;
</script>`;

async function withPage(viewport, run) {
  const server = createServer(async (request, response) => {
    const url = new URL(request.url, 'http://127.0.0.1');
    if (url.pathname === '/') { response.writeHead(200, { 'content-type': 'text/html; charset=utf-8' }); return response.end(PAGE); }
    try {
      const file = path.join(ROOT, path.normalize(url.pathname));
      if (!file.startsWith(ROOT + path.sep + 'web' + path.sep)) throw new Error('outside');
      const bytes = await readFile(file);
      response.writeHead(200, { 'content-type': TYPES[path.extname(file)] || 'application/octet-stream' });
      response.end(bytes);
    } catch { response.writeHead(404, { 'content-type': 'application/json' }); response.end('{}'); }
  });
  await new Promise((resolve) => server.listen(0, '127.0.0.1', resolve));
  let browser = null;
  try {
    const { chromium } = await import(process.env.PLAYWRIGHT_MODULE || 'playwright');
    browser = await chromium.launch({ headless: true, executablePath: process.env.CHROMIUM_PATH, args: ['--no-sandbox'] });
    const page = await (await browser.newContext({ viewport })).newPage();
    page.setDefaultTimeout(6000);
    await page.goto(`http://127.0.0.1:${server.address().port}/`);
    await page.waitForFunction(() => window.ready === true, null, { timeout: 20000 });
    await run(page);
  } finally {
    await browser?.close();
    await new Promise((resolve) => server.close(resolve));
  }
}

const chips = (page) => page.locator('.composer-suggestion:visible').allTextContents();
const openWith = (page, state) => page.evaluate(async (state) => { Object.assign(window.state, state); await window.openSession(); }, state);
const PHONE = { width: 390, height: 844 };

test('suggestions show when the status is saved, and a click sends one without touching the draft', async () => {
  await withPage(PHONE, async (page) => {
    const run = { id: 'r1', session_id: 's1', status: 'completed', created_at: 5 };
    await openWith(page, { runs: [run] });
    assert.deepEqual(await chips(page), [], 'nothing shows before the status is saved');
    await page.fill('.composer-input', 'my unsent draft');
    await page.evaluate((run) => {
      state.runs = [{ ...run, suggestions: ['Add tests', 'Release it'] }];
      window.rowSaved({ flag_run_id: 'r1', flag: 'complete', notification_pending: false });
    }, run);
    // Well inside the 15 s idle poll.
    await page.locator('.composer-suggestion').first().waitFor({ timeout: 4000 });
    assert.deepEqual(await chips(page), ['Add tests', 'Release it']);
    await page.locator('.composer-suggestion', { hasText: 'Release it' }).click();
    await page.waitForFunction(() => window.sent.length === 1);
    assert.deepEqual(await page.evaluate(() => window.sent), ['Release it']);
    assert.equal(await page.inputValue('.composer-input'), 'my unsent draft');
    await page.evaluate(() => { state.runs = [{ id: 'r2', session_id: 's1', status: 'running', created_at: 6 }, ...state.runs]; });
    await page.waitForFunction(() => document.querySelector('.composer-run-activity').dataset.state === 'running');
    await page.waitForTimeout(1500);
    assert.deepEqual(await chips(page), [], 'a new run takes the suggestions away');
  });
});

test('a failed run offers the fixed prompts, a reader who cannot send none', async () => {
  await withPage(PHONE, async (page) => {
    const runs = [{ id: 'r1', session_id: 's1', status: 'failed', created_at: 5 }];
    await openWith(page, { runs, access: { can_send: true } });
    assert.deepEqual(await chips(page), ['Retry', 'Continue']);
    await openWith(page, { runs, access: { can_send: false } });
    assert.deepEqual(await chips(page), []);
  });
});

test('chips scroll sideways on one line on a phone and wrap on a desktop', async () => {
  const suggestions = ['Write the release notes for this change and show them', 'Run the whole test suite once more on this version', 'Explain what is still left to do before we release it'];
  const runs = [{ id: 'r1', session_id: 's1', status: 'completed', created_at: 5, suggestions }];
  const shape = (page) => page.evaluate(() => {
    const strip = document.querySelector('.composer-suggestions');
    const host = strip.parentElement;
    const boxes = [...strip.children].map((chip) => chip.getBoundingClientRect());
    const right = host?.querySelector('.carousel-chevron-right');
    return { lines: new Set(boxes.map((box) => Math.round(box.top))).size, first: Math.round(boxes[0].left), scrolls: strip.scrollWidth > strip.clientWidth,
      page: document.documentElement.scrollWidth <= innerWidth, carousel: strip.classList.contains('carousel'),
      host: host?.classList.contains('carousel-host'), fadeRight: strip.classList.contains('carousel-fade-right'),
      fadeLeft: strip.classList.contains('carousel-fade-left'), rightShown: Boolean(right && !right.hidden),
      buttonsInside: Boolean(host && [...host.querySelectorAll('.carousel-chevron')].some((button) => strip.contains(button))) };
  });
  await withPage(PHONE, async (page) => {
    await openWith(page, { runs });
    await page.waitForFunction(() => {
      const strip = document.querySelector('.composer-suggestions');
      return strip?.classList.contains('carousel') && (strip.scrollWidth <= strip.clientWidth || strip.classList.contains('carousel-fade-right'));
    });
    const found = await shape(page);
    assert.deepEqual([found.lines, found.scrolls, found.page], [1, true, true], JSON.stringify(found));
    assert.ok(found.first >= 8, 'the first chip lines up with the message box, not the screen edge: ' + found.first);
    assert.deepEqual([found.carousel, found.host, found.fadeRight, found.fadeLeft, found.rightShown, found.buttonsInside], [true, true, true, false, true, false], JSON.stringify(found));
  });
  await withPage({ width: 720, height: 800 }, async (page) => {
    await openWith(page, { runs });
    await page.waitForFunction(() => document.querySelector('.composer-suggestions')?.classList.contains('carousel'));
    const found = await shape(page);
    assert.deepEqual([found.lines > 1, found.scrolls, found.page], [true, false, true], JSON.stringify(found));
    assert.deepEqual([found.carousel, found.host, found.fadeRight, found.fadeLeft, found.rightShown], [true, true, false, false, false], JSON.stringify(found));
  });
});
