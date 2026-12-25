// The build audit card in a builder's chat: a question about numbered findings offers its three
// fixed choices with an optional comment and no free-text row; other audit cards keep "Something
// else…". Runs the real panels module against a static server with a stub client, at phone and
// desktop width.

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

const word = 'x'.repeat(120);
const question = ('This change was sent back 3 times. Still open: finding 3: ' + word + ' ').padEnd(600, 'and more words ').slice(0, 600);
const CHOICES = ['Proceed anyway', 'Fix it first', 'Stop this change'];

// Mounts the panels with one card; `answers` collects what the stub client was sent, and a
// truthy `window.refuse` makes it reject.
async function mount(page, data) {
  await page.evaluate(async ({ data }) => {
    const { mountPanels } = await import('/web/chat/panels/panels.js');
    const surface = document.body, band = document.createElement('div'), list = document.createElement('div');
    surface.append(band, list);
    window.answers = [];
    const client = { answerComponent: async (sid, id, body) => {
      if (window.refuse) throw Error('The broker is busy; try again.');
      window.answers.push(body.answer);
      return {};
    } };
    const transcript = { placeCards() {}, setPanelAnswers() {} };
    const panels = mountPanels({ surface, band, list, sessionId: 's1', client, refresh: async () => {}, transcript, request: async () => ({}) });
    panels.components([{ revision: 1, component: { id: 'card-1', type: 'audit_card', authority: 'user_reply', title: 'Audit card', data, lifecycle: {} } }]);
  }, { data });
  await page.waitForSelector('.v3-audit-card');
}

const card = (page) => page.evaluate(() => {
  const root = document.querySelector('.v3-audit-card');
  const error = root.querySelector('.v3-reply-error');
  return {
    from: root.querySelector('.v3-audit-from')?.textContent,
    radios: [...root.querySelectorAll('input[type=radio]')].map((input) => input.value),
    other: /Something else/.test(root.textContent),
    comment: Boolean(root.querySelector('textarea.v3-reply-comment')),
    error: error && !error.hidden ? error.textContent : '',
    wide: document.documentElement.scrollWidth <= innerWidth + 1,
    locked: [...root.querySelectorAll('input,textarea')].every((input) => input.disabled),
    text: root.textContent,
  };
});
const submit = (page) => page.evaluate(() => document.querySelector('.v3-audit-card form').requestSubmit());

let browser;
try {
  browser = await chromium.launch({ headless: true, executablePath: process.env.CHROMIUM_PATH, args: ['--no-sandbox'] });
  for (const viewport of [{ width: 390, height: 844 }, { width: 1280, height: 900 }]) {
    const base = 'http://127.0.0.1:' + server.address().port + '/';
    const finding = { from: 'auditor', audit_id: 'aud-1', criterion: 'c1', stage: 'pre', prompt: question, choices: CHOICES, batch: 'finding', findings: [3] };
    {
      const page = await browser.newPage({ viewport });
      const errors = []; page.on('pageerror', (e) => errors.push(e.message));
      await page.goto(base);
      await mount(page, finding);
      let seen = await card(page);
      // 1. Three choices, no free-text row, a comment box, the finding number, no sideways overflow.
      assert.deepEqual(seen.radios.filter((value) => CHOICES.includes(value)), CHOICES);
      assert.equal(seen.other, false);
      assert.equal(seen.comment, true);
      assert.match(seen.from, /From the build auditor · finding 3$/);
      assert.equal(seen.wide, true, 'no sideways scroll at ' + viewport.width + ' px');
      // 2. Nothing picked: the card says so and sends nothing.
      await submit(page);
      await page.waitForFunction(() => !document.querySelector('.v3-audit-card .v3-reply-error').hidden);
      seen = await card(page);
      assert.equal(seen.error, 'Pick an answer first.');
      assert.deepEqual(await page.evaluate(() => window.answers), []);
      // 4. A refused answer shows the error, and the form stays usable.
      await page.evaluate(() => { window.refuse = true; });
      await page.locator('.v3-audit-card input[type=radio][value="Fix it first"]').check({ force: true });
      await submit(page);
      await page.waitForFunction(() => document.querySelector('.v3-audit-card .v3-reply-error').textContent.includes('busy'));
      seen = await card(page);
      assert.equal(seen.error, 'The broker is busy; try again.');
      assert.equal(await page.locator('.v3-audit-card input[type=radio][value="Proceed anyway"]').isDisabled(), false);
      // 3. A choice with a comment sends both and locks the card with the comment shown.
      await page.evaluate(() => { window.refuse = false; });
      await page.locator('.v3-audit-card input[type=radio][value="Proceed anyway"]').check({ force: true });
      await page.locator('.v3-audit-card textarea.v3-reply-comment').fill('The guard in line 40 covers it.');
      await submit(page);
      await page.waitForFunction(() => window.answers.length === 1);
      assert.deepEqual(await page.evaluate(() => window.answers), [{ choice: 'Proceed anyway', text: 'The guard in line 40 covers it.' }]);
      await page.waitForFunction(() => [...document.querySelectorAll('.v3-audit-card input')].every((input) => input.disabled));
      assert.equal(await page.evaluate(() => document.querySelector('.v3-audit-card textarea.v3-reply-comment')?.value), 'The guard in line 40 covers it.');
      assert.deepEqual(errors, []);
      await page.close();
    }
    {
      // 5. A card without a batch keeps "Something else…" and sends its text.
      const page = await browser.newPage({ viewport });
      await page.goto(base);
      await mount(page, { from: 'auditor', audit_id: 'aud-1', criterion: 'c1', stage: 'pre', prompt: 'Did you want Z?', choices: ['Yes, keep Z', 'No, remove Z'] });
      const seen = await card(page);
      assert.equal(seen.other, true);
      assert.equal(seen.comment, false);
      assert.match(seen.from, /criterion c1$/);
      await page.evaluate(() => {
        const other = [...document.querySelectorAll('.v3-audit-card input[type=radio]')].find((input) => !['Yes, keep Z', 'No, remove Z'].includes(input.value));
        other.click();
      });
      await page.locator('.v3-audit-card input[type=text], .v3-audit-card textarea').first().fill('Keep Z only for admins');
      await submit(page);
      await page.waitForFunction(() => window.answers.length === 1);
      assert.deepEqual(await page.evaluate(() => window.answers), [{ text: 'Keep Z only for admins' }]);
      await page.close();
    }
  }
  console.log('audit card: finding questions (three choices, comment, no free text, empty and refused answers) and other cards, phone and desktop: ok');
} finally {
  await browser?.close();
  server.close();
}
