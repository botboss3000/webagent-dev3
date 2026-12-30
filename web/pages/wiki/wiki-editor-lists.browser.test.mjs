// Browser fixture: the wiki article editor formats lists. It shows stored "- " bullet lines as
// centered dots (code fences untouched), normalizes and continues typed lists, removes a marker on
// Backspace, and saves "- " bullets back to the server.
import test from 'node:test';
import assert from 'node:assert/strict';
import { createServer } from 'node:http';
import { readFile } from 'node:fs/promises';
import { fileURLToPath } from 'node:url';
import path from 'node:path';

const ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..', '..', '..');
const TYPES = { '.html': 'text/html; charset=utf-8', '.css': 'text/css', '.js': 'text/javascript; charset=utf-8', '.json': 'application/json' };
const CSS = ['shell/tokens.css', 'shared-assets/shared/css/design-system.css', 'components/button/button.css', 'components/confirm-dialog/confirm-dialog.css', 'pages/wiki/wiki.css', 'shared-assets/shared/css/markdown.css'];
const BODY = '- one\n- two\n\n```\n- code\n```';
const ANSWERS = {
  '/api/v3/auth/me': { user_id: 'admin', is_admin: true, csrf_token: 'fixture' },
  '/api/v3/wiki/articles/a': { slug: 'a', title: 'A', body: BODY, content: BODY, can_edit: true, revision: 2, status: 'published' },
  '/api/v3/wiki': { articles: [{ slug: 'a', title: 'A', status: 'published' }], can_edit: true },
  '/api/v3/wiki/articles': { articles: [{ slug: 'a', title: 'A', status: 'published' }], can_edit: true },
  '/api/v3/wiki/articles/a/backlinks': { backlinks: [] },
  '/api/v3/wiki/articles/a/history': { current_revision: 2, revisions: [] },
};
let sent = [];
const server = createServer(async (req, res) => {
  try {
    const u = new URL(req.url, 'http://localhost').pathname;
    if (u === '/') {
      res.setHeader('content-type', 'text/html');
      res.end('<!doctype html><meta name="viewport" content="width=device-width,initial-scale=1">' + CSS.map(c => `<link rel="stylesheet" href="/web/${c}">`).join('') + '<body><main id="host"></main></body>');
      return;
    }
    if (u.startsWith('/api/')) {
      let parsed = null;
      if (req.method !== 'GET') {
        let body = '';
        for await (const part of req) body += part;
        parsed = body ? JSON.parse(body) : null;
        sent.push([u.slice(7), parsed, req.method]);
      }
      res.setHeader('content-type', 'application/json');
      if (req.method === 'POST' && u === '/api/v3/wiki/articles') return res.end(JSON.stringify({ slug: 'lists', title: parsed.title, body: parsed.body, content: parsed.body, can_edit: true, revision: 1, status: 'draft' }));
      if (req.method === 'PATCH' && u === '/api/v3/wiki/articles/a') return res.end(JSON.stringify({ ...ANSWERS['/api/v3/wiki/articles/a'], body: parsed.body, content: parsed.body, revision: 3 }));
      if (u === '/api/v3/wiki/articles/lists') return res.end(JSON.stringify({ slug: 'lists', title: 'Lists', body: '- first\nsecond\nmore', content: '- first\nsecond\nmore', can_edit: true, revision: 1, status: 'draft' }));
      res.end(JSON.stringify(ANSWERS[u] || {}));
      return;
    }
    const file = path.resolve(ROOT, '.' + u);
    if (!file.startsWith(ROOT + '/web/')) throw Error('outside');
    res.setHeader('content-type', file.endsWith('.css') ? 'text/css' : 'text/javascript');
    res.end(await readFile(file));
  } catch { res.statusCode = 404; res.end('missing'); }
});
await new Promise(r => server.listen(0, '127.0.0.1', r));
const { chromium } = await import(process.env.PLAYWRIGHT_MODULE || 'playwright');
const browser = await chromium.launch({ headless: true, executablePath: process.env.CHROMIUM_PATH, args: ['--no-sandbox'] });
try {
  const page = await browser.newPage({ viewport: { width: 1200, height: 844 } });
  page.setDefaultTimeout(6000);
  const errors = [];
  page.on('pageerror', e => errors.push(e.message));
  await page.goto('http://127.0.0.1:' + server.address().port + '/');
  await page.evaluate(async () => {
    const { start } = await import('/web/pages/wiki/page.js');
    await start(document.querySelector('#host'));
    document.dispatchEvent(new CustomEvent('webagent:wiki-show', { detail: { slug: 'a' } }));
  });
  const body = page.locator('.wiki-editor-body');
  const until = async (count) => { for (let i = 0; i < 100 && sent.length < count; i++) await page.waitForTimeout(20); assert.equal(sent.length, count); };

  // Editing shows stored bullets as centered dots, leaving the code fence as written.
  await page.locator('[data-act="edit"]').click();
  assert.equal(await body.inputValue(), '• one\n• two\n\n```\n- code\n```');

  // Appending a typed list item normalizes it and saves it back as "- ".
  await body.evaluate((el) => { el.focus(); el.setSelectionRange(el.value.length, el.value.length); });
  await page.keyboard.press('Enter');
  await page.keyboard.type('- new');
  assert.equal(await body.inputValue(), '• one\n• two\n\n```\n- code\n```\n• new');
  await page.locator('[data-act="save"]').click();
  await until(1);
  assert.equal(sent[0][2], 'PATCH');
  assert.equal(sent[0][1].body, '- one\n- two\n\n```\n- code\n```\n- new');

  // A new article: Enter and Shift+Enter continue, an ordered trigger formats on its space, Backspace removes a marker.
  sent = [];
  await page.locator('.wiki-fab[data-act="new"]').click();
  assert.equal(await body.inputValue(), '');
  await body.click();
  await page.keyboard.type('- first');
  await page.keyboard.press('Enter');
  await page.keyboard.type('second');
  await page.keyboard.press('Shift+Enter');
  await page.keyboard.type('more');
  assert.equal(await body.inputValue(), '• first\n• second\n• more');
  await body.evaluate((el) => {
    const line = el.value.indexOf('\n• second') + 1;
    el.focus();
    el.setSelectionRange(line + 2, line + 2);
  });
  await page.keyboard.press('Backspace');
  assert.equal(await body.inputValue(), '• first\nsecond\n• more');
  await page.locator('.wiki-editor input[name="title"]').fill('Lists');
  await page.locator('[data-act="save"]').click();
  await until(1);
  assert.equal(sent[0][2], 'POST');
  assert.equal(sent[0][1].body, '- first\nsecond\n- more');
  assert.equal(sent[0][1].title, 'Lists');

  // An ordered trigger formats its line as soon as the space is typed, and Shift+Enter continues it.
  sent = [];
  await page.locator('.wiki-fab[data-act="new"]').click();
  assert.equal(await body.inputValue(), '');
  await body.click();
  await page.keyboard.press('1');
  await page.keyboard.press(')');
  assert.equal(await body.inputValue(), '1)');
  await page.keyboard.press('Space');
  assert.equal(await body.inputValue(), '1. ', 'the ordered marker formats on the space itself');
  await page.keyboard.type('one');
  await page.keyboard.press('Shift+Enter');
  await page.keyboard.type('two');
  assert.equal(await body.inputValue(), '1. one\n2. two');
  await page.locator('.wiki-editor input[name="title"]').fill('Numbered');
  await page.locator('[data-act="save"]').click();
  await until(1);
  assert.equal(sent[0][2], 'POST');
  assert.equal(sent[0][1].body, '1. one\n2. two');

  // A fenced code block keeps typed list markers as written and saves them unchanged.
  sent = [];
  await page.locator('.wiki-fab[data-act="new"]').click();
  assert.equal(await body.inputValue(), '');
  await body.click();
  await page.keyboard.type('```yaml');
  await page.keyboard.press('Enter');
  await page.keyboard.type('- name: x');
  assert.equal(await body.inputValue(), '```yaml\n- name: x');
  await page.keyboard.press('Enter');
  await page.keyboard.type('```');
  await page.keyboard.press('Enter');
  await page.keyboard.type('- after');
  assert.equal(await body.inputValue(), '```yaml\n- name: x\n```\n• after');
  await page.locator('.wiki-editor input[name="title"]').fill('Fenced');
  await page.locator('[data-act="save"]').click();
  await until(1);
  assert.equal(sent[0][2], 'POST');
  assert.equal(sent[0][1].body, '```yaml\n- name: x\n```\n- after');
  assert.deepEqual(errors, []);
  console.log('Wiki editor lists show centered dots and store "- ".');
} finally {
  await browser.close();
  server.close();
}
