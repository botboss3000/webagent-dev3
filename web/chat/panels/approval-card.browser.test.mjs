// The approval card of a critical call: an automation's tools are listed with what they are for and
// limited to, and "Save this check for training" is ticked by default and sent with either answer.
// Runs the real panels module against a static server with a stub client, at phone and desktop width.

import http from 'node:http';
import fs from 'node:fs/promises';
import path from 'node:path';
import assert from 'node:assert/strict';
const { chromium } = await import(process.env.PLAYWRIGHT_MODULE || 'playwright');
const root = path.resolve(new URL('../../..', import.meta.url).pathname);
const TYPES = { '.css': 'text/css; charset=utf-8', '.js': 'text/javascript; charset=utf-8', '.mjs': 'text/javascript; charset=utf-8' };
const server = http.createServer(async (req, res) => {
  try {
    const url = new URL(req.url, 'http://localhost');
    if (url.pathname === '/') {
      res.setHeader('content-type', 'text/html');
      res.end('<!doctype html><meta name="viewport" content="width=device-width,initial-scale=1">'
        + '<link rel="stylesheet" href="/web/shared-assets/shared/css/design-system.css">'
        + '<link rel="stylesheet" href="/web/chat/panels/panels.css">'
        + '<style>*,*::before,*::after{box-sizing:border-box}html,body{margin:0}</style><body></body>');
      return;
    }
    const file = path.resolve(root, '.' + url.pathname);
    if (!file.startsWith(root + '/web/')) throw Error('outside');
    res.setHeader('content-type', TYPES[path.extname(file)] || 'application/octet-stream');
    res.end(await fs.readFile(file));
  } catch {
    res.statusCode = 404;
    res.end('missing');
  }
});
await new Promise((resolve) => server.listen(0, '127.0.0.1', resolve));

async function mount(page, pending) {
  await page.evaluate(async ({ pending }) => {
    const { mountPanels } = await import('/web/chat/panels/panels.js');
    document.body.replaceChildren();
    const surface = document.body, band = document.createElement('div'), list = document.createElement('div');
    surface.append(band, list);
    window.sent = [];
    const client = { decide: async (id, body) => { window.sent.push(body); return {}; } };
    const transcript = { placeCards() {}, setPanelAnswers() {} };
    const panels = mountPanels({ surface, band, list, sessionId: 's1', client, refresh: async () => {}, transcript, request: async () => ({}) });
    panels.runs([{ id: 'r1', session_id: 's1', status: 'waiting_approval', pending }]);
  }, { pending });
  await page.waitForSelector('.chat-action-actions');
}
const press = async (page, label) => {
  await page.evaluate((label) => [...document.querySelectorAll('.chat-action-actions button')].find((b) => b.textContent.trim() === label).click(), label);
  await page.waitForFunction(() => window.sent.length === 1);
  return page.evaluate(() => window.sent[0]);
};
const guard = { line: 'Guard: unclear whether you asked for this', can_save: true };
const tools = [
  { tool: 'message_session', purpose: 'send the report <b>daily</b>', only: { session_id: 'x'.repeat(120) } },
  { tool: 'gh_pr_create', purpose: 'open the change' },
];
const plan = { id: 'p1', name: 'schedule_task', arguments: { prompt: 'report' }, guard, automation_tools: tools };

let browser;
try {
  browser = await chromium.launch({ headless: true, executablePath: process.env.CHROMIUM_PATH, args: ['--no-sandbox'] });
  for (const viewport of [{ width: 390, height: 844 }, { width: 1280, height: 900 }]) {
    const page = await browser.newPage({ viewport });
    await page.goto('http://127.0.0.1:' + server.address().port + '/');
    await mount(page, plan);
    const seen = await page.evaluate(() => ({
      items: [...document.querySelectorAll('.chat-action-automation li')].map((item) => item.textContent),
      markup: document.querySelectorAll('.chat-action-automation b').length,
      ticked: document.querySelector('.chat-action-example input').checked,
      fits: document.documentElement.scrollWidth <= innerWidth + 1,
      text: document.body.textContent,
    }));
    assert.equal(seen.items.length, 2);
    assert.match(seen.items[0], /message_session – send the report <b>daily<\/b>Only with session_id: x/);
    assert.match(seen.items[1], /With any details/);
    assert.equal(seen.markup, 0);
    assert.equal(seen.ticked, true);
    assert.ok(seen.fits, 'the card fits the width');
    assert.match(seen.text, /Approve this automation/);
    if (process.env.SHOT) await page.screenshot({ path: process.env.SHOT + '-' + viewport.width + '.png' });
    assert.equal((await press(page, 'Approve')).save_example, true);

    // Unticked, the answer says so; a refusal carries the choice too.
    await mount(page, { ...plan, id: 'p2', automation_tools: undefined, guard_hold: true });
    assert.equal(await page.locator('.chat-action-automation').count(), 0);
    await page.locator('.chat-action-example input').uncheck();
    const denied = await press(page, 'Deny');
    assert.equal(denied.decision, 'deny');
    assert.equal(denied.save_example, false);

    // A call no model judged offers nothing to save, and nothing is sent about it.
    await mount(page, { ...plan, id: 'p3', guard: undefined, automation_tools: undefined });
    assert.equal(await page.locator('.chat-action-example').count(), 0);
    assert.equal('save_example' in await press(page, 'Approve'), false);
    await page.close();
  }
  // A narrow card with many long choices starts at its end inside the shared carousel and scrolls back.
  const narrow = await browser.newPage({ viewport: { width: 300, height: 600 } });
  await narrow.goto('http://127.0.0.1:' + server.address().port + '/');
  await narrow.evaluate(async () => {
    const { createChatAction } = await import('/web/chat/core/approval-card.js');
    document.body.replaceChildren(createChatAction({ title: 'Many choices', actions: [
      { label: 'Approve this long action', kind: 'approve', run: () => {} },
      { label: 'Another long choice', kind: 'neutral', run: () => {} },
      { label: 'Third long choice', kind: 'neutral', run: () => {} },
      { label: 'Deny this long action', kind: 'deny', run: () => {} },
    ] }));
  });
  await narrow.waitForSelector('.chat-action-actions');
  await narrow.waitForFunction(() => {
    const strip = document.querySelector('.chat-action-actions'), host = strip.parentElement;
    return strip.scrollWidth > strip.clientWidth + 1 && strip.scrollLeft > 0 && host.classList.contains('carousel-host')
      && strip.classList.contains('carousel-fade-left') && !host.querySelector('.carousel-chevron-left')?.hidden;
  });
  const row = await narrow.evaluate(() => {
    const strip = document.querySelector('.chat-action-actions'), host = strip.parentElement;
    const left = host.querySelector('.carousel-chevron-left'), right = host.querySelector('.carousel-chevron-right');
    return { scrollLeft: strip.scrollLeft, max: strip.scrollWidth - strip.clientWidth, fadeLeft: strip.classList.contains('carousel-fade-left'),
      fadeRight: strip.classList.contains('carousel-fade-right'), leftShown: !left.hidden, rightHidden: right.hidden,
      buttonsInside: [...host.querySelectorAll('.carousel-chevron')].some((button) => strip.contains(button)) };
  });
  assert.ok(row.max > 1, 'the choices overflow the narrow card');
  assert.ok(Math.abs(row.scrollLeft - row.max) <= 2, 'the row still starts scrolled to its end');
  assert.equal(row.fadeLeft, true);
  assert.equal(row.fadeRight, false);
  assert.equal(row.leftShown, true);
  assert.equal(row.rightHidden, true);
  assert.equal(row.buttonsInside, false);
  await narrow.locator('.carousel-chevron-left').click();
  await narrow.waitForFunction(() => {
    const strip = document.querySelector('.chat-action-actions');
    return strip.scrollLeft < strip.scrollWidth - strip.clientWidth - 10;
  });
  await narrow.close();
  console.log('approval card: ok');
} finally {
  await browser?.close();
  server.close();
}
