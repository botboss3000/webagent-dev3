// Cards in a chat with several people (docs/shared-conversations.md): someone who may not decide
// sees the approval greyed with who it waits for, and it stays greyed after a click and a refresh; a
// panel shown to someone else cannot be answered; the chat's owner can only end another person's
// interrupted run. Runs the real panels module against a static server with a stub client, at phone
// and desktop width.

import http from 'node:http';
import fs from 'node:fs/promises';
import path from 'node:path';
import assert from 'node:assert/strict';
const { chromium } = await import(process.env.PLAYWRIGHT_MODULE || 'playwright');
const root = path.resolve(new URL('../../..', import.meta.url).pathname);
const TYPES = { '.css': 'text/css; charset=utf-8', '.js': 'text/javascript; charset=utf-8' };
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

let browser;
try {
  browser = await chromium.launch({ headless: true, executablePath: process.env.CHROMIUM_PATH, args: ['--no-sandbox'] });
  for (const mobile of [false, true]) {
    const context = await browser.newContext({ viewport: mobile ? { width: 390, height: 844 } : { width: 1200, height: 900 }, isMobile: mobile, hasTouch: mobile });
    const page = await context.newPage();
    page.setDefaultTimeout(6000);
    const errors = [];
    page.on('pageerror', (error) => errors.push(error.message));
    await page.goto('http://127.0.0.1:' + server.address().port + '/');
    await page.evaluate(async () => {
      const { mountPanels } = await import('/web/chat/panels/panels.js');
      const surface = document.body, band = document.createElement('div'), list = document.createElement('div');
      surface.append(band, list);
      window.calls = [];
      const call = (name) => async (...args) => { window.calls.push([name, ...args]); return {}; };
      const client = { decide: call('decide'), cancel: call('cancel'), recover: call('recover'), answerComponent: call('answer'), dismissComponent: call('dismiss') };
      window.panels = mountPanels({ surface, band, list, sessionId: 's1', client, refresh: async () => {}, transcript: { placeCards() {}, setPanelAnswers() {} }, request: async () => ({}) });
    });
    const waiting = (pending) => page.evaluate((call) => window.panels.runs([{ id: 'r1', session_id: 's1', status: 'waiting_approval', can_decide: false, can_stop: false, pending: call }]), pending);
    const buttons = () => page.locator('.chat-action.is-waiting .chat-action-actions button').evaluateAll((nodes) => nodes.map((node) => [node.textContent, node.disabled, node.getAttribute('aria-disabled')]));
    const greyed = [['Deny', true, 'true'], ['Approve', true, 'true']];
    const card = page.locator('.chat-action.is-waiting');

    // Someone else's call: the server names the tool only.
    const theirs = { id: 'a1', name: 'file_write', can_decide: false, waiting_message: 'Waiting for Ana to decide', remember: { any: true } };
    await waiting(theirs);
    assert.match(await card.innerText(), /Need approval: file_write/);
    assert.match(await card.innerText(), /Waiting for Ana to decide/);
    assert.equal(await card.locator('.chat-action-code, .chat-action-detail-toggle, .chat-action-remember').count(), 0);
    assert.deepEqual(await buttons(), greyed);
    await card.getByRole('button', { name: 'Approve', exact: true }).click({ force: true });
    await waiting({ ...theirs, waiting_message: 'Waiting for Ana B to decide' });
    assert.match(await card.innerText(), /Waiting for Ana B to decide/);
    assert.deepEqual(await buttons(), greyed);
    assert.deepEqual(await page.evaluate(() => window.calls), []);
    assert.match(await page.locator('.chat-approval-announcer').evaluate((node) => new Promise((done) => setTimeout(() => done(node.textContent), 200))), /^Waiting for Ana to decide$/);

    // Their own call: they can read what they asked for, not decide it.
    await waiting({ ...theirs, id: 'a2', arguments: { path: 'notes.md' } });
    await card.getByRole('button', { name: 'file_write', exact: true }).click();
    assert.match(await card.innerText(), /notes\.md/);
    assert.deepEqual(await buttons(), greyed);

    // An interrupted run of someone else: the owner may end it, nobody else may do anything.
    const interrupted = (canStop) => page.evaluate((can_stop) => window.panels.runs([{ id: 'r2', session_id: 's1', status: 'recovery', uncertain: true, can_decide: false, can_stop, pending: null, uncertain_calls: [{ call_id: 'c1', name: 'shell' }] }]), canStop);
    await interrupted(false);
    assert.equal(await page.locator('#chat-action-panel button').count(), 0);
    await interrupted(true);
    assert.deepEqual(await page.locator('#chat-action-panel .chat-action-action').allInnerTexts(), ['End run']);
    assert.equal(await page.locator('#chat-action-panel .chat-action-actions').evaluate((row) => row.parentElement.classList.contains('carousel-host')), true, 'the action row uses the shared carousel');
    await page.getByRole('button', { name: 'End run', exact: true }).click();
    assert.deepEqual(await page.evaluate(() => window.calls.splice(0).map((call) => call.slice(0, 2))), [['cancel', 'r2']]);

    // A panel shown to someone else is greyed; without the flag it can be answered as always.
    const ask = (can_answer) => page.evaluate((flag) => window.panels.components([{ revision: 1, ...(flag === null ? {} : { can_answer: flag }), component: { id: flag === false ? 'p1' : 'p2', type: 'choice', authority: 'user_reply', title: 'Pick one', data: { prompt: 'Which?', options: [{ id: 'a', label: 'A' }, { id: 'b', label: 'B' }] }, lifecycle: {} } }]), can_answer);
    await ask(false);
    const panel = page.locator('.v3-reply-panel');
    assert.equal(await panel.locator('input:enabled, textarea:enabled, button:enabled:not(.v3-reply-chev)').count(), 0);
    assert.match(await panel.innerText(), /Only the chat owner or the person this was shown to can answer it/);
    await ask(null);
    await panel.locator('.v3-reply-option').first().click();
    await panel.getByRole('button', { name: 'Submit', exact: true }).click();
    await page.waitForFunction(() => window.calls.length === 1);
    assert.deepEqual(await page.evaluate(() => window.calls[0][3].answer), { option_id: 'a' });
    assert.equal(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth + 1), true, 'no sideways scroll');
    assert.deepEqual(errors, []);
    await context.close();
  }
  console.log('Shared-chat cards: greyed approval and panel, End run, phone and desktop.');
} finally {
  await browser?.close();
  server.close();
}
