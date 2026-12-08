// Browser fixture for the page search: one field filters the marked containers, shows a group
// while it or one of its containers matches, and restores everything when cleared.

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
const heading = (id, title) => {
  const row = document.createElement('p');
  row.className = 'page-search-demo-group';
  row.dataset.searchGroup = id;
  row.dataset.search = title;
  row.textContent = title;
  return row;
};
const item = (text, group, haystack) => {
  const row = document.createElement('li');
  row.dataset.searchItem = '';
  row.dataset.searchIn = group;
  if (haystack !== undefined) row.dataset.search = haystack;
  row.textContent = text;
  return row;
};

host.append(
  heading('shapes', 'Shapes'),
  item('Alpha', 'shapes'),
  item('Beta', 'shapes'),
  heading('cards', 'Cards'),
  item('Gamma', 'cards'),
  item('Delta', 'cards'),
  item('Zeta', 'cards', 'hidden word'),
);

const search = createPageSearch({ label: 'Search the specimen', placeholder: 'Filter', root: host });
host.prepend(search.element);

window.fixture = {
  search,
  rows: () => [...host.querySelectorAll('[data-search-item]')].map((node) => ({
    text: node.textContent,
    hidden: node.hasAttribute('data-search-hidden'),
  })),
  groups: () => [...host.querySelectorAll('[data-search-group]')].map((node) => ({
    id: node.dataset.searchGroup,
    hidden: node.hasAttribute('data-search-hidden'),
  })),
  value: () => search.element.querySelector('.page-search-input').value,
  clearHidden: () => search.element.querySelector('.page-search-clear').hidden,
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

test('the page search filters containers and keeps their groups', async () => {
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
        groups: window.fixture.groups(),
        value: window.fixture.value(),
        clearHidden: window.fixture.clearHidden(),
      }));

      let current = await state();
      assert.ok(current.rows.every((row) => !row.hidden), `every row starts visible at ${width}px`);
      assert.ok(current.groups.every((group) => !group.hidden), 'every group starts visible');
      assert.equal(current.clearHidden, true, 'the clear button is hidden with no query');

      await page.fill('.page-search-input', 'alp');
      current = await state();
      assert.deepEqual(current.rows.map((row) => [row.text, row.hidden]), [
        ['Alpha', false], ['Beta', true], ['Gamma', true], ['Delta', true], ['Zeta', true],
      ], `only the matching row stays at ${width}px`);
      assert.deepEqual(current.groups, [{ id: 'shapes', hidden: false }, { id: 'cards', hidden: true }]);
      assert.equal(current.clearHidden, false, 'the clear button appears with a query');

      await page.fill('.page-search-input', 'cards');
      current = await state();
      assert.deepEqual(current.rows.map((row) => [row.text, row.hidden]), [
        ['Alpha', true], ['Beta', true], ['Gamma', false], ['Delta', false], ['Zeta', false],
      ], 'a matching group keeps every row under it');
      assert.deepEqual(current.groups, [{ id: 'shapes', hidden: true }, { id: 'cards', hidden: false }]);

      await page.fill('.page-search-input', 'hidden');
      current = await state();
      assert.deepEqual(current.rows.map((row) => [row.text, row.hidden]), [
        ['Alpha', true], ['Beta', true], ['Gamma', true], ['Delta', true], ['Zeta', false],
      ], 'data-search overrides the visible text');
      assert.deepEqual(current.groups, [{ id: 'shapes', hidden: true }, { id: 'cards', hidden: false }]);

      await page.click('.page-search-clear');
      current = await state();
      assert.ok(current.rows.every((row) => !row.hidden), 'clearing restores every row');
      assert.ok(current.groups.every((group) => !group.hidden), 'clearing restores every group');
      assert.equal(current.value, '');
      assert.equal(current.clearHidden, true);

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
