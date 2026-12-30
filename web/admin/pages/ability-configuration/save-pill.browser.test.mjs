// Browser fixture for the Ability configuration page's save pill: it floats in the page column and lists each
// drafted setting in plain words, one undo takes back one setting, and Save sends the rest. Only the API is a fixture.
import test from 'node:test';
import assert from 'node:assert/strict';
import { createServer } from 'node:http';
import { readFile } from 'node:fs/promises';
import { fileURLToPath } from 'node:url';
import path from 'node:path';

const WEB = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '../../..');
const TYPES = { '.css': 'text/css', '.js': 'text/javascript', '.json': 'application/json' };
const TOOL = 'abilities/Web/web_access/tools/web_fetch/web_fetch.tool.json';
const SKILL = 'abilities/Web/web_access/skills/web_access.skill.md';
const FILES = { [TOOL]: JSON.stringify({ effect: 'read', parameters: { properties: { url: { maxLength: 100 } } } }), [SKILL]: 'one\ntwo\n' };
const page$ = `<!doctype html><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1">
<link rel="stylesheet" href="/web/shell/tokens.css"><link rel="stylesheet" href="/web/components/button/button.css">
<style>body{margin:0}main{display:flex;flex-direction:column;height:100dvh}.content-body{flex:1;overflow-y:auto;padding:16px}</style>
<main><div class="content-body"><div id="mount"></div></div></main>`;

test('drafts read as plain lines in the save pill, each with its own undo', async () => {
  let drafts, writes;
  const server = createServer(async (request, response) => {
    const url = new URL(request.url, 'http://x'), send = (body, type = 'application/json') => { response.setHeader('content-type', type); response.end(typeof body === 'string' || Buffer.isBuffer(body) ? body : JSON.stringify(body)); };
    let text = ''; for await (const part of request) text += part;
    const at = url.pathname.replace('/api/v3', '');
    if (at === '/') return send(page$, 'text/html');
    if (at === '/auth/me') return send({ is_admin: true, user_id: 'fixture', csrf_token: 'fixture' });
    if (at === '/agents/shared_default/abilities') return send({ abilities: [{ id: 'web_access', name: 'Web Access', group: 'Web', group_name: 'Web', readiness: 'ready', installed: true, visibility: 'loaded', tools: [{ name: 'web_fetch', supported: true }] }] });
    if (at === '/admin/app-defaults/file') { const content = FILES[url.searchParams.get('path')]; return send({ exists: content !== undefined, content }); }
    if (at === '/admin/app-defaults/save') { writes.push('save'); drafts = { revision: drafts.revision + 1, files: {} }; return send({ revision: drafts.revision, live: ['a'] }); }
    if (at === '/admin/app-defaults/drafts') {
      if (request.method === 'GET') return send(drafts);
      const body = JSON.parse(text); writes.push(body); drafts.revision++;
      if (body.draft) drafts.files[body.path] = { draft: body.draft, stale: false }; else delete drafts.files[body.path];
      return send({ revision: drafts.revision });
    }
    try { return send(await readFile(path.join(WEB, at.slice('/web/'.length))), TYPES[path.extname(at)] || 'application/octet-stream'); } catch { response.statusCode = 404; return send({}); }
  });
  await new Promise(resolve => server.listen(0, '127.0.0.1', resolve));
  const { chromium } = await import(process.env.PLAYWRIGHT_MODULE || 'playwright');
  const browser = await chromium.launch({ headless: true, executablePath: process.env.CHROMIUM_PATH, args: ['--no-sandbox'] });
  try {
    for (const [width, light] of [[390, true], [1280, false]]) {
      writes = [];
      drafts = { revision: 1, files: {
        [TOOL]: { draft: { content: JSON.stringify({ effect: 'write', parameters: { properties: { url: { maxLength: 200 } } } }) }, stale: false },
        [SKILL]: { draft: { content: 'one\ntwo\nthree\n' }, stale: false },
      } };
      const context = await browser.newContext({ viewport: { width, height: 800 }, hasTouch: width === 390, isMobile: width === 390, reducedMotion: 'reduce' });
      const page = await context.newPage(), errors = [];
      page.on('pageerror', error => errors.push(String(error))); page.setDefaultTimeout(8000);
      await page.goto('http://127.0.0.1:' + server.address().port + '/');
      if (light) await page.evaluate(() => document.body.classList.add('light-mode'));
      await page.evaluate(async () => { const { start } = await import('/web/admin/pages/ability-configuration/page.js'); await start(document.getElementById('mount')); });
      const count = number => page.waitForFunction(n => (document.querySelector('.save-pill.has-changes .save-pill-count')?.textContent || '0') === String(n), number);
      await count(3);
      assert.equal(await page.evaluate(() => document.querySelector('.save-pill').parentElement === document.querySelector('main')), true, 'it floats in the page column');
      assert.equal(await page.getByRole('button', { name: 'Preview changes' }).count(), 0);
      await page.locator('.save-pill-more').click();
      const lines = page.locator('.popover.is-open .save-pill-list li');
      await lines.nth(2).waitFor(); // the list opens a moment after the press
      assert.deepEqual(await lines.locator('span').allTextContents(), ['Web Access › web_fetch: effect read → write', 'Web Access › web_fetch: url, max length 100 → 200', 'Web Access guidance: 1 line added']);
      const box = await page.locator('.save-pill-popover').boundingBox();
      assert.ok(box.x >= 0 && box.x + box.width <= width && box.y >= 0, 'the list is on screen');
      if (process.env.SHOTS) await page.screenshot({ path: path.join(process.env.SHOTS, 'ability-configuration-' + width + '.png') });
      await lines.first().getByRole('button').click();
      await count(2);
      assert.deepEqual(JSON.parse(writes[0].draft.content), { effect: 'read', parameters: { properties: { url: { maxLength: 200 } } } }, 'only that setting went back');
      await lines.first().getByRole('button').click();
      await count(1);
      assert.equal(writes[1].draft, null, 'nothing else was left of that file');
      await page.locator('.save-pill-save').click();
      await count(0);
      assert.equal(writes.at(-1), 'save');
      assert.deepEqual(errors, []);
      await context.close();
    }
  } finally { await browser.close(); await new Promise(resolve => server.close(resolve)); }
});
