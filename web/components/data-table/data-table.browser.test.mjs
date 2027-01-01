// Browser fixture: the shared data table scrolls sideways with pinned columns and no horizontal
// fade mask, while the shared scrollbar script still marks and reserves the scroller's gutter.
import test from 'node:test';
import assert from 'node:assert/strict';
import { createServer } from 'node:http';
import { readFile } from 'node:fs/promises';
import { fileURLToPath } from 'node:url';
import path from 'node:path';

const ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..', '..', '..');
const TYPES = { '.css': 'text/css; charset=utf-8', '.js': 'text/javascript; charset=utf-8', '.json': 'application/json' };
const PAGE = `<!doctype html><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1">
<link rel="stylesheet" href="/web/shell/tokens.css">
<link rel="stylesheet" href="/web/components/data-table/data-table.css">
<link rel="stylesheet" href="/web/components/scrollbars/scrollbars.css">
<script src="/web/components/scrollbars/scrollbars.js" defer></script>
<style>*,*::before,*::after{box-sizing:border-box}html,body{margin:0}#host{padding:20px;width:360px}</style>
<div id="host"></div>
<script type="module">
import { createDataTable } from '/web/components/data-table/data-table.js';
const rows = Array.from({ length: 5 }, (_, i) => ({ id: i, name: 'Task ' + i, runs: i * 3, repeats: 'Daily', last: 'Dec 26', took: '2 min', cost: '$0.42' }));
const table = createDataTable({
  label: 'Tasks', rows,
  columns: [
    { key: 'name', label: 'Task', main: true },
    { key: 'runs', label: 'Runs', width: 64, align: 'right', keep: true },
    { key: 'repeats', label: 'Repeats', width: 90 },
    { key: 'last', label: 'Last Run', width: 90 },
    { key: 'took', label: 'Took', width: 70, align: 'right' },
    { key: 'cost', label: 'Cost', width: 70, align: 'right', end: true },
  ],
});
document.querySelector('#host').append(table.element);
window.table = table;
window.ready = true;
</script>`;

async function withPage(run) {
  const server = createServer(async (request, response) => {
    const url = new URL(request.url, 'http://127.0.0.1');
    if (url.pathname === '/') {
      response.writeHead(200, { 'content-type': 'text/html; charset=utf-8' });
      return response.end(PAGE);
    }
    try {
      const file = path.join(ROOT, path.normalize(url.pathname));
      if (!file.startsWith(ROOT + path.sep + 'web' + path.sep)) throw new Error('outside');
      const bytes = await readFile(file);
      response.writeHead(200, { 'content-type': TYPES[path.extname(file)] || 'application/octet-stream' });
      response.end(bytes);
    } catch {
      response.writeHead(404);
      response.end('{}');
    }
  });
  await new Promise((resolve) => server.listen(0, '127.0.0.1', resolve));
  const { chromium } = await import(process.env.PLAYWRIGHT_MODULE || 'playwright');
  const browser = await chromium.launch({ headless: true, executablePath: process.env.CHROMIUM_PATH, args: ['--no-sandbox'] });
  try {
    const page = await browser.newPage({ viewport: { width: 800, height: 600 } });
    page.setDefaultTimeout(6000);
    const errors = [];
    page.on('pageerror', (error) => errors.push(error.message));
    await page.goto(`http://127.0.0.1:${server.address().port}/`);
    await page.waitForFunction(() => window.ready === true);
    await page.waitForFunction(() => {
      const list = document.querySelector('.datatable-list');
      return list && list.clientWidth > 0 && list.style.getPropertyValue('--dt-least') && list.classList.contains('wa-scroll-x');
    });
    await run(page);
    assert.deepEqual(errors, []);
  } finally {
    await browser?.close();
    await new Promise((resolve) => server.close(resolve));
  }
}

test('data tables scroll sideways with no horizontal fade mask or fade attributes', async () => {
  await withPage(async (page) => {
    const seen = await page.evaluate(async () => {
      const list = document.querySelector('.datatable-list');
      const style = getComputedStyle(list);
      const before = { mask: style.maskImage || style.webkitMaskImage || 'none', waFade: list.dataset.waFade || '',
        fadingX: list.hasAttribute('data-wa-fading-x'), left: list.hasAttribute('data-wa-left'), right: list.hasAttribute('data-wa-right'),
        mark: document.querySelectorAll('.datatable-mark').length, scrollWidth: list.scrollWidth, clientWidth: list.clientWidth };
      list.scrollLeft = list.scrollWidth;
      await new Promise((resolve) => requestAnimationFrame(() => requestAnimationFrame(resolve)));
      const after = { fadingX: list.hasAttribute('data-wa-fading-x'), left: list.hasAttribute('data-wa-left'), right: list.hasAttribute('data-wa-right'),
        mask: getComputedStyle(list).maskImage || getComputedStyle(list).webkitMaskImage || 'none', scrollLeft: list.scrollLeft };
      return { before, after, sticky: getComputedStyle(document.querySelector('.datatable-main')).position,
        marked: list.classList.contains('wa-scroll-x'), fitting: list.classList.contains('is-fitting') };
    });
    assert.ok(seen.before.scrollWidth > seen.before.clientWidth + 1, 'the fixture table overflows sideways');
    assert.equal(seen.before.mask, 'none');
    assert.equal(seen.before.waFade, '');
    assert.equal(seen.before.fadingX || seen.before.left || seen.before.right, false);
    assert.equal(seen.before.mark, 0);
    assert.equal(seen.after.fadingX || seen.after.left || seen.after.right, false);
    assert.equal(seen.after.mask, 'none');
    assert.ok(seen.after.scrollLeft > 0, 'the list still scrolls sideways');
    assert.equal(seen.sticky, 'sticky');
    assert.equal(seen.marked, true, 'the shared scrollbar still marks the sideways scroller');
    assert.equal(seen.fitting, false);
  });
});

test('narrow data tables still give the main column way while scrolling', async () => {
  await withPage(async (page) => {
    await page.evaluate(() => { document.querySelector('#host').style.width = '340px'; });
    await page.waitForFunction(() => {
      const list = document.querySelector('.datatable-list');
      return list.clientWidth === 300 && list.style.getPropertyValue('--dt-least') === '126px' && list.classList.contains('is-narrow');
    });
    const before = await page.evaluate(() => ({
      least: document.querySelector('.datatable-list').style.getPropertyValue('--dt-least'),
      shift: document.querySelector('.datatable-list').style.getPropertyValue('--dt-shift'),
      width: document.querySelector('.datatable-main').getBoundingClientRect().width,
    }));
    await page.evaluate(() => { const list = document.querySelector('.datatable-list'); list.scrollLeft = 120; });
    await page.waitForFunction(() => document.querySelector('.datatable-list').style.getPropertyValue('--dt-shift') !== '0px');
    const after = await page.evaluate(() => ({
      shift: document.querySelector('.datatable-list').style.getPropertyValue('--dt-shift'),
      width: document.querySelector('.datatable-main').getBoundingClientRect().width,
    }));
    assert.ok(parseFloat(before.least) > 0);
    assert.notEqual(after.shift, before.shift);
    assert.ok(after.width < before.width, 'the main column narrows as the extra columns scroll in');
  });
});

test('a column is dragged by its header, the order stays, and the reset button puts the usual one back', async () => {
  await withPage(async (page) => {
    const heads = () => page.evaluate(() => [...document.querySelectorAll('.datatable-head [data-move]')].map((cell) => cell.textContent));
    const reset = page.locator('.datatable-reset'), usual = await heads();
    assert.equal(await reset.isDisabled(), true, 'nothing to put back yet');
    await page.setViewportSize({ width: 1200, height: 600 });
    await page.evaluate(() => { document.querySelector('#host').style.width = '900px'; });
    // The table folds its columns anew a frame or two after the resize: measure once the header stands still.
    await page.evaluate(async () => {
      const at = () => [...document.querySelectorAll('.datatable-head > *')].map((cell) => cell.getBoundingClientRect().x).join();
      for (let same = 0, last = at(); same < 5;) { await new Promise(requestAnimationFrame); const now = at(); same = now === last ? same + 1 : 0; last = now; }
    });
    const cell = (text) => page.locator('.datatable-head [data-move]', { hasText: text });
    const from = await cell('Took').boundingBox(), to = await cell('Repeats').boundingBox();
    await page.mouse.move(from.x + from.width / 2, from.y + from.height / 2);
    await page.mouse.down();
    await page.mouse.move(from.x - 10, from.y + from.height / 2, { steps: 4 });
    await page.locator('.datatable-ghost').getByText('Took').waitFor();
    await page.mouse.move(to.x + 4, to.y + to.height / 2, { steps: 8 });
    await page.mouse.up();
    const moved = await heads();
    assert.ok(moved.indexOf('Took') < moved.indexOf('Repeats'), moved.join());
    assert.equal(await page.locator('.datatable-ghost, .datatable-drop').count(), 0);
    const row = await page.evaluate(() => [...document.querySelectorAll('.datatable-row:not(.datatable-head)')].at(0).textContent);
    assert.ok(row.indexOf('2 min') < row.indexOf('Daily'), 'the rows follow: ' + row);
    await page.reload(); await page.waitForFunction(() => window.ready === true);
    assert.deepEqual(await heads(), moved, 'kept in this browser');
    await cell('Took').focus(); await page.keyboard.press('Shift+ArrowRight');
    assert.ok((await heads()).indexOf('Took') > moved.indexOf('Took'), 'and with the keyboard');
    // Dropped at the front while the table is partly scrolled, a column still shows whole.
    await page.evaluate(() => { document.querySelector('#host').style.width = '360px'; });
    await page.waitForFunction(() => document.querySelector('.datatable-list').scrollWidth > document.querySelector('.datatable-list').clientWidth + 1);
    await page.evaluate(() => { document.querySelector('.datatable-list').scrollLeft = 1000; });
    const last = await cell('Last Run').boundingBox();
    const main = await page.locator('.datatable-head .datatable-main').boundingBox();
    await page.mouse.move(last.x + last.width - 8, last.y + 12); await page.mouse.down();
    await page.mouse.move(main.x + main.width + 40, last.y + 12, { steps: 6 }); await page.mouse.up();
    const shown = await cell('Last Run').boundingBox(), frozen = await page.locator('.datatable-head .datatable-main').boundingBox();
    assert.ok(shown.x >= frozen.x + frozen.width - 1, JSON.stringify({ shown, frozen }));
    await reset.click();
    assert.deepEqual(await heads(), usual);
    assert.equal(await page.evaluate(() => Object.keys(localStorage).filter((key) => key.startsWith('appcore.data-table')).length), 0);
  });
});
