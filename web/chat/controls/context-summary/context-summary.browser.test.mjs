// Browser fixture: the Context view of Chat options (context-summary.js), mounted through its real
// panelItem row with the real shared components (control-popover-panel, expanding-composer,
// button). Only the client's usage read is stubbed. It proves, in Chromium:
//   - the scrolling body's edge classes and chevrons follow real overflow (follow-ups item 2);
//   - at phone and desktop width, in light and dark, the bar, legend, note composer and
//     Compact now render with no horizontal overflow (follow-ups item 3, render part);
//   - the bar's label names only the drawn segments, not the response reserve.
import test from 'node:test';
import assert from 'node:assert/strict';
import { createServer } from 'node:http';
import { readFile } from 'node:fs/promises';
import { fileURLToPath } from 'node:url';
import path from 'node:path';

const ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..', '..', '..', '..');
const TYPES = { '.html': 'text/html; charset=utf-8', '.css': 'text/css', '.js': 'text/javascript; charset=utf-8', '.mjs': 'text/javascript; charset=utf-8', '.json': 'application/json', '.svg': 'image/svg+xml' };

// A measured call: tools, three instruction parts, a summary block and recent history.
const USAGE = {
  latest: {
    context_controls: { bytes_per_token: 4, context_tokens: 200000, output_reserve_tokens: 16000 },
    context_layout: {
      schemas_bytes: 40000,
      instruction_bytes: 30000,
      instructions: [{ kind: 'prompt', bytes: 10000 }, { kind: 'skills', bytes: 12000 }, { kind: 'main_notes', bytes: 8000 }],
      history_bytes: 90000,
      history: [{ kind: 'summary', bytes: 30000 }, { kind: 'history', bytes: 60000, tail: true }],
      per_step_bytes: 0,
    },
  },
};

const PAGE = `<!doctype html><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1">
<link rel="stylesheet" href="/web/shell/tokens.css"><link rel="stylesheet" href="/web/components/button/button.css">
<body><div id="host" style="height:440px;display:flex;flex-direction:column;box-sizing:border-box;padding:8px"></div>
<script type="module">
import { panelItem } from '/web/chat/controls/context-summary/context-summary.js';
window.mount = async (usage) => {
  const host = document.getElementById('host');
  const context = {
    session: 'fixture-session',
    client: { usage: async () => usage, compact: async () => ({ status: 'nothing_to_fold' }) },
    note() {},
    push(title, view) { host.replaceChildren(view); },
  };
  const row = await panelItem(context);
  host.append(row);
  row.click();
};
window.ready = true;
</script>`;

async function withPage(viewport, theme, run) {
  const server = createServer(async (request, response) => {
    const url = new URL(request.url, 'http://127.0.0.1');
    if (url.pathname === '/') { response.writeHead(200, { 'content-type': TYPES['.html'] }); return response.end(PAGE); }
    try {
      const file = path.join(ROOT, path.normalize(url.pathname));
      if (!file.startsWith(ROOT)) throw new Error('outside');
      const bytes = await readFile(file);
      response.writeHead(200, { 'content-type': TYPES[path.extname(file)] || 'application/octet-stream' });
      response.end(bytes);
    } catch { response.writeHead(404); response.end('{}'); }
  });
  await new Promise((resolve) => server.listen(0, '127.0.0.1', resolve));
  let browser = null;
  try {
    const { chromium } = await import(process.env.PLAYWRIGHT_MODULE || 'playwright');
    browser = await chromium.launch({ headless: true, executablePath: process.env.CHROMIUM_PATH, args: ['--no-sandbox'] });
    const page = await (await browser.newContext({ viewport })).newPage();
    const errors = [];
    page.on('pageerror', (error) => errors.push(error.message));
    await page.goto(`http://127.0.0.1:${server.address().port}/`);
    await page.waitForFunction(() => window.ready === true);
    if (theme === 'light') await page.evaluate(() => document.body.classList.add('light-mode'));
    await page.evaluate((usage) => window.mount(usage), USAGE);
    await page.waitForSelector('.context-panel .context-bar');
    await run(page);
    assert.deepEqual(errors, []);
  } finally {
    await browser?.close();
    await new Promise((resolve) => server.close(resolve));
  }
}

const edges = (page) => page.$eval('.context-panel-scroll', (box) => ({
  up: box.classList.contains('can-scroll-up'),
  down: box.classList.contains('can-scroll-down'),
  top: box.querySelector('.context-panel-body').scrollTop,
}));

test('context panel: scroll fades and chevrons follow real overflow', async () => {
  await withPage({ width: 390, height: 844 }, 'dark', async (page) => {
    // Grow the body past its height with real rows.
    await page.evaluate(() => {
      const body = document.querySelector('.context-panel-body');
      for (let i = 0; i < 40; i += 1) body.append(Object.assign(document.createElement('div'), { textContent: `Filler row ${i}`, style: 'line-height:24px' }));
    });
    await page.waitForFunction(() => {
      const body = document.querySelector('.context-panel-body');
      return body.scrollHeight > body.clientHeight + 40 && document.querySelector('.context-panel-scroll').classList.contains('can-scroll-down');
    });
    assert.deepEqual(await edges(page), { up: false, down: true, top: 0 });
    assert.equal(await page.isVisible('button[aria-label="Scroll down"]'), true);
    assert.equal(await page.isVisible('button[aria-label="Scroll up"]'), false);

    // A chevron click scrolls; wait for smooth scrolling to settle.
    await page.click('button[aria-label="Scroll down"]');
    await page.waitForFunction(() => document.querySelector('.context-panel-scroll').classList.contains('can-scroll-up'));
    const moved = await edges(page);
    assert.ok(moved.top > 0, 'Scroll down moved the body');

    // At the end, only the top edge fades.
    await page.$eval('.context-panel-body', (body) => { body.scrollTop = body.scrollHeight; });
    await page.waitForFunction(() => !document.querySelector('.context-panel-scroll').classList.contains('can-scroll-down'));
    const end = await edges(page);
    assert.equal(end.up, true);
    assert.equal(end.down, false);
    assert.equal(await page.isVisible('button[aria-label="Scroll up"]'), true);

    const before = end.top;
    await page.click('button[aria-label="Scroll up"]');
    await page.waitForFunction((from) => document.querySelector('.context-panel-body').scrollTop < from - 1, before);
  });
});

for (const viewport of [{ width: 390, height: 844 }, { width: 1280, height: 900 }]) {
  for (const theme of ['light', 'dark']) {
    test(`context panel renders at ${viewport.width}x${viewport.height} in ${theme}`, async () => {
      await withPage(viewport, theme, async (page) => {
        assert.ok(await page.isVisible('.context-bar'), 'bar');
        assert.ok(await page.$$eval('.context-bar .context-seg', (s) => s.length) >= 5, 'bar segments');
        assert.ok(await page.$$eval('.context-legend-row', (r) => r.length) >= 5, 'legend rows');
        assert.ok(await page.isVisible('.context-panel-foot .expanding-composer'), 'note composer');
        const compact = page.getByRole('button', { name: 'Compact now' });
        assert.equal(await compact.isVisible(), true, 'Compact now');
        const overflow = await page.$eval('.context-panel', (panel) => {
          const box = panel.getBoundingClientRect();
          const wide = [...panel.querySelectorAll('*')].filter((el) => {
            const r = el.getBoundingClientRect();
            return r.width > 0 && (r.right > box.right + 1 || r.left < box.left - 1);
          }).map((el) => el.className);
          return { scroll: panel.scrollWidth - panel.clientWidth, wide, page: document.documentElement.scrollWidth - innerWidth };
        });
        assert.deepEqual(overflow, { scroll: 0, wide: [], page: 0 });
      });
    });
  }
}

test('context panel: bar label lists drawn segments, not the response reserve', async () => {
  await withPage({ width: 1280, height: 900 }, 'dark', async (page) => {
    const label = await page.getAttribute('.context-bar', 'aria-label');
    assert.match(label, /^Context used/);
    for (const name of ['Tool definitions', 'Prompt', 'Skills', 'Main Notes', 'Summary block', 'Conversation']) {
      assert.ok(label.includes(name), `label names ${name}: ${label}`);
    }
    assert.ok(!/reserved for the response/i.test(label), label);
    assert.ok(!/reserved for response/i.test(label), label);
  });
});
