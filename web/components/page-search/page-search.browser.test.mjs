// Browser fixture for the page search: a query replaces the page's list with the containers
// that match, in the page's own order, and clearing puts every container back where it was.

import test from 'node:test';
import assert from 'node:assert/strict';
import { createServer } from 'node:http';
import { readFile } from 'node:fs/promises';
import { fileURLToPath } from 'node:url';
import path from 'node:path';

const HERE = path.dirname(fileURLToPath(import.meta.url));
const WEB = path.resolve(HERE, '../..');

const TYPES = {
  '.html': 'text/html; charset=utf-8',
  '.css': 'text/css; charset=utf-8',
  '.js': 'text/javascript; charset=utf-8',
  '.mjs': 'text/javascript; charset=utf-8',
};

const HTML = `<!DOCTYPE html>
<html lang="en"><head><meta charset="utf-8">
<title>Page search fixture</title>
<link rel="stylesheet" href="/web/shell/tokens.css">
<link rel="stylesheet" href="/web/components/page-search/page-search.css">
</head><body><div id="host"></div><script type="module" src="/fixture.js"></script></body></html>`;

const FIXTURE = `
import { createPageSearch } from '/web/components/page-search/page-search.js';

const host = document.getElementById('host');
const list = document.createElement('div');
list.className = 'fixture-list';
const heading = (id, title) => {
  const row = document.createElement('p');
  row.className = 'page-search-demo-group';
  row.dataset.searchGroup = id;
  row.dataset.search = title;
  row.textContent = title;
  list.append(row);
};
const item = (text, group, haystack) => {
  const row = document.createElement('li');
  row.className = 'spl-item';
  row.dataset.searchItem = '';
  row.dataset.searchIn = group;
  if (haystack !== undefined) row.dataset.search = haystack;
  const button = document.createElement('button');
  button.type = 'button';
  button.className = 'spl-row';
  button.textContent = text;
  row.append(button);
  list.append(row);
};

heading('shapes', 'Shapes');
item('Alpha', 'shapes');
item('Beta', 'shapes');
heading('cards', 'Cards');
item('Gamma', 'cards');
item('Delta', 'cards');
item('Zeta', 'cards', 'hidden word');

const search = createPageSearch({ label: 'Search the specimen', placeholder: 'Filter', root: host });
host.append(search.element, list);
search.setList(list);

window.fixture = {
  search,
  rows: () => [...host.querySelectorAll('[data-search-item]')].map((node) => ({
    text: node.textContent,
    result: !!node.closest('.page-search-matches'),
    parent: node.parentElement?.className || '',
  })),
  value: () => search.element.querySelector('.search-field-input').value,
  clearHidden: () => search.element.querySelector('.search-field-clear').hidden,
  resultsHidden: () => host.querySelector('.page-search-results').hidden,
  status: () => host.querySelector('.page-search-status').textContent,
  listHidden: () => list.hasAttribute('data-search-hidden'),
  anchored: () => search.element.nextElementSibling?.className || '',
  leftovers: () => host.querySelectorAll('.page-search-matches > *').length,
};
`;

function startServer() {
  const server = createServer(async (request, response) => {
    const url = new URL(request.url, 'http://127.0.0.1');
    const send = (status, body, type = 'application/json; charset=utf-8') => {
      response.writeHead(status, { 'content-type': type, 'cache-control': 'no-store' });
      response.end(body);
    };
    if (url.pathname === '/fixture.html') return send(200, HTML, TYPES['.html']);
    if (url.pathname === '/fixture.js') return send(200, FIXTURE, TYPES['.js']);
    if (!url.pathname.startsWith('/web/')) return send(404, '{"error":"not found"}');
    const file = path.join(WEB, url.pathname.slice('/web/'.length));
    try {
      const body = await readFile(file);
      return send(200, body, TYPES[path.extname(file)] || 'application/octet-stream');
    } catch {
      return send(404, '{"error":"not found"}');
    }
  });
  return new Promise((resolve) => {
    server.listen(0, '127.0.0.1', () => resolve({ server, origin: `http://127.0.0.1:${server.address().port}` }));
  });
}

test('the page search shows the matching containers as results', async () => {
  const { chromium } = await import(process.env.PLAYWRIGHT_MODULE || 'playwright');
  const { server, origin } = await startServer();
  const browser = await chromium.launch({
    headless: true,
    executablePath: process.env.CHROMIUM_PATH,
    args: ['--no-sandbox'],
  });
  try {
    for (const [width, light] of [[1280, false], [390, true]]) {
      const context = await browser.newContext({
        viewport: { width, height: width === 390 ? 844 : 900 },
        hasTouch: width === 390,
        isMobile: width === 390,
      });
      const page = await context.newPage();
      const errors = [];
      page.on('pageerror', (error) => errors.push(String(error)));
      page.setDefaultTimeout(8000);
      await page.goto(`${origin}/fixture.html`, { waitUntil: 'load' });
      if (light) await page.evaluate(() => document.body.classList.add('light-mode'));
      await page.waitForFunction(() => window.fixture && window.fixture.rows().length === 5);

      const state = () => page.evaluate(() => ({
        rows: window.fixture.rows(),
        value: window.fixture.value(),
        clearHidden: window.fixture.clearHidden(),
        resultsHidden: window.fixture.resultsHidden(),
        status: window.fixture.status(),
        listHidden: window.fixture.listHidden(),
        anchored: window.fixture.anchored(),
        leftovers: window.fixture.leftovers(),
      }));
      const results = (current) => current.rows.filter((row) => row.result).map((row) => row.text);

      let current = await state();
      assert.equal(current.resultsHidden, true, `no results before a query at ${width}px`);
      assert.equal(current.listHidden, false, 'the page list shows with no query');
      assert.equal(current.clearHidden, true, 'the clear button is hidden with no query');
      assert.deepEqual(current.rows.map((row) => row.text), ['Alpha', 'Beta', 'Gamma', 'Delta', 'Zeta'],
        'every container starts in the list');

      await page.fill('.search-field-input', 'alp');
      current = await state();
      assert.equal(current.resultsHidden, false, 'a query shows results');
      assert.equal(current.listHidden, true, 'the page list steps aside while results show');
      assert.equal(current.status, '1 result', 'the count names how many containers matched');
      assert.equal(current.anchored, 'page-search-results', 'the results sit directly under the field');
      assert.deepEqual(results(current), ['Alpha'], `the matching row itself is the result at ${width}px`);
      assert.ok(current.rows.filter((row) => !row.result).every((row) => row.parent === 'fixture-list'),
        'the rows that do not match stay in the list');
      assert.equal(current.clearHidden, false, 'the clear button appears with a query');

      await page.fill('.search-field-input', 'cards');
      current = await state();
      assert.equal(current.status, '3 results');
      assert.deepEqual(results(current), ['Gamma', 'Delta', 'Zeta'],
        'a matching group shows every container it holds');

      await page.fill('.search-field-input', 'hidden');
      current = await state();
      assert.deepEqual(results(current), ['Zeta'], 'data-search overrides the visible text');

      await page.fill('.search-field-input', 'zzz');
      current = await state();
      assert.deepEqual(results(current), [], 'a query matching nothing shows no containers');
      assert.equal(current.status, 'No results for "zzz"', 'the field says nothing matched');
      assert.equal(current.resultsHidden, false, 'the empty result state still shows');

      await page.fill('.search-field-input', 'alp');
      await page.click('.page-search-matches .spl-row');
      current = await state();
      assert.equal(current.value, '', 'opening a result clears the query');
      assert.equal(current.resultsHidden, true, 'the results close with the query');
      assert.equal(current.listHidden, false, 'the page list returns');

      await page.fill('.search-field-input', 'a');
      await page.click('.search-field-clear');
      current = await state();
      assert.equal(current.value, '', 'the clear button empties the field');
      assert.equal(current.resultsHidden, true, 'clearing closes the results');
      assert.equal(current.listHidden, false, 'clearing shows the page list again');
      assert.deepEqual(current.rows.map((row) => row.text), ['Alpha', 'Beta', 'Gamma', 'Delta', 'Zeta'],
        'clearing puts every container back in the page order');
      assert.ok(current.rows.every((row) => !row.result), 'no container stays a result');
      assert.equal(current.leftovers, 0, 'the result list is emptied');

      const overflow = await page.evaluate(() => document.documentElement.scrollWidth - document.documentElement.clientWidth);
      assert.ok(overflow <= 1, `no horizontal overflow at ${width}px (${overflow})`);
      assert.deepEqual(errors, [], `no page errors: ${errors.join(' | ')}`);
      await context.close();
    }
  } finally {
    await browser.close();
    await new Promise((resolve) => server.close(resolve));
  }
});
