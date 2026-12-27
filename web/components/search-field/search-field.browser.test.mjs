// The one Search field: typing, clearing by button and by Escape, and its size on a touch screen.
import test from 'node:test';
import assert from 'node:assert/strict';
import http from 'node:http';
import path from 'node:path';
import {readFile} from 'node:fs/promises';

const root = path.resolve(new URL('../../..', import.meta.url).pathname);
const TYPES = {'.js': 'text/javascript', '.css': 'text/css', '.json': 'application/json'};

test('a search field types, clears and is easy to press on a phone', async () => {
  const server = http.createServer(async (request, response) => {
    const name = new URL(request.url, 'http://x').pathname;
    if (name === '/') { response.setHeader('content-type', 'text/html'); response.end('<!doctype html><meta name="viewport" content="width=device-width"><link rel="stylesheet" href="/web/shell/tokens.css"><link rel="stylesheet" href="/web/components/search-field/search-field.css"><body></body>'); return; }
    const file = path.resolve(root, '.' + name);
    try { if (!file.startsWith(root + '/web/')) throw Error('outside'); const body = await readFile(file); response.setHeader('content-type', TYPES[path.extname(file)] || 'text/plain'); response.end(body); } catch { response.statusCode = 404; response.end(); }
  });
  await new Promise((done) => server.listen(0, '127.0.0.1', done));
  const {chromium} = await import(process.env.PLAYWRIGHT_MODULE || 'playwright');
  const browser = await chromium.launch({headless: true, executablePath: process.env.CHROMIUM_PATH, args: ['--no-sandbox']});
  try {
    for (const phone of [false, true]) {
      const context = await browser.newContext(phone ? {viewport: {width: 390, height: 800}, hasTouch: true, isMobile: true} : {viewport: {width: 1200, height: 800}});
      const page = await context.newPage();
      await page.goto(`http://127.0.0.1:${server.address().port}/`);
      await page.evaluate(async () => {
        const {createSearchField} = await import('/web/components/search-field/search-field.js');
        window.heard = [];
        document.body.append(createSearchField({label: 'Search things', onInput: (text) => window.heard.push(text)}).element);
      });
      const field = page.getByRole('searchbox', {name: 'Search things'}), clear = page.locator('.search-field-clear');
      assert.equal(await clear.isVisible(), false, 'nothing to clear yet');
      await field.click(); await page.keyboard.type('ab');
      assert.equal(await clear.isVisible(), true);
      await clear.click();
      assert.equal(await field.inputValue(), '');
      await field.click(); await page.keyboard.type('c'); await page.keyboard.press('Escape');
      assert.equal(await field.inputValue(), '', 'Escape clears it');
      assert.deepEqual(await page.evaluate(() => window.heard), ['a', 'ab', '', 'c', '']);
      if (phone) assert.ok((await field.boundingBox()).height >= 44, 'tall enough for a finger');
      await context.close();
    }
  } finally { await browser.close(); server.close(); }
});
