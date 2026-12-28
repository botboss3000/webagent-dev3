// Browser fixture: a chat Markdown table sits on the chat's own background with rounded corners
// from the configured chat theme's panel radius; its grid draws only inner lines inside the frame
// and a pinned column repaints the chat card or bubble background picture behind it.

import test from 'node:test';
import assert from 'node:assert/strict';
import { createServer } from 'node:http';
import { readFile } from 'node:fs/promises';
import { fileURLToPath } from 'node:url';
import path from 'node:path';

const WEB = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..', '..');
const CARD_SVG = '<svg xmlns="http://www.w3.org/2000/svg" width="160" height="160"><rect width="160" height="160" fill="#f4e8d0"/><rect width="80" height="80" fill="#d97a6c"/><rect x="80" y="80" width="80" height="80" fill="#6fa8dc"/></svg>';
const BUBBLE_SVG = '<svg xmlns="http://www.w3.org/2000/svg" width="120" height="120"><rect width="120" height="120" fill="#e8f0d8"/><rect x="0" y="40" width="120" height="40" fill="#8bbf6a"/></svg>';
const PAGE = `<!doctype html><meta charset="utf-8">
<link rel="stylesheet" href="/web/shell/tokens.css">
<link rel="stylesheet" href="/web/chat/messages/messages.css">
<style>body { margin: 0 } #chat { position: relative; box-sizing: border-box; width: 720px; max-width: 100vw; height: 340px; padding: 16px; overflow: clip }
  .chat-messages { position: absolute; inset: 16px; overflow-y: auto }</style>
<body class="light-mode"><div id="chat" class="chat-surface"><div class="chat-messages"><div class="spacer" id="spacer" style="height: 0"></div><div class="chat-messages-inner"><div class="bubble-row bubble-row-agent" id="row"></div></div></div></div>
<script type="module">
import { fitTables } from '/web/chat/messages/rich.js';
import { applyChatLook } from '/web/components/appearance/chat-look.js';
window.fitTables = fitTables; window.applyChatLook = applyChatLook; window.ready = true;
</script>`;

function startServer() {
  const server = createServer(async (request, response) => {
    const url = new URL(request.url, 'http://127.0.0.1');
    if (url.pathname === '/') {
      response.writeHead(200, { 'content-type': 'text/html; charset=utf-8' });
      return response.end(PAGE);
    }
    if (url.pathname === '/img/card.svg' || url.pathname === '/img/bubble.svg') {
      response.writeHead(200, { 'content-type': 'image/svg+xml' });
      return response.end(url.pathname.endsWith('card.svg') ? CARD_SVG : BUBBLE_SVG);
    }
    try {
      const file = path.join(WEB, '..', path.normalize(url.pathname));
      if (!file.startsWith(WEB)) throw new Error('outside');
      const body = await readFile(file);
      const type = file.endsWith('.css') ? 'text/css; charset=utf-8'
        : file.endsWith('.js') || file.endsWith('.mjs') ? 'text/javascript; charset=utf-8'
          : file.endsWith('.svg') ? 'image/svg+xml' : 'application/octet-stream';
      response.writeHead(200, { 'content-type': type });
      response.end(body);
    } catch {
      response.writeHead(404);
      response.end('{}');
    }
  });
  return new Promise((resolve) => {
    server.listen(0, '127.0.0.1', () => resolve({ server, origin: `http://127.0.0.1:${server.address().port}` }));
  });
}

const WIDE_COLUMNS = ['Region', 'Owner', 'Status', 'Opened', 'Updated', 'Priority', 'Estimate', 'Notes'];

test('chat tables use the chat background and the chat theme panel corners', async () => {
  const { chromium } = await import(process.env.PLAYWRIGHT_MODULE || 'playwright');
  const { server, origin } = await startServer();
  const browser = await chromium.launch({ headless: true, executablePath: process.env.CHROMIUM_PATH, args: ['--no-sandbox'] });
  try {
    for (const [width, light] of [[1280, false], [1280, true], [390, false], [390, true]]) {
      const context = await browser.newContext({
        viewport: { width, height: width === 390 ? 844 : 900 },
        hasTouch: width === 390,
        isMobile: width === 390,
      });
      const page = await context.newPage();
      const errors = [];
      page.on('pageerror', (error) => errors.push(String(error)));
      page.setDefaultTimeout(8000);

      await page.goto(origin + '/', { waitUntil: 'load' });
      await page.waitForFunction(() => window.ready === true);
      if (light) await page.evaluate(() => document.body.classList.add('light-mode'));

      const seen = await page.evaluate((columns) => {
        const host = document.querySelector('#chat');
        const row = document.querySelector('#row');
        const paint = 'rgb(230, 240, 250)';
        host.style.background = paint;
        const make = (cols, rows, labels) => {
          row.replaceChildren();
          const bubble = document.createElement('div');
          bubble.className = 'bubble bubble-agent bubble-md';
          const table = document.createElement('table');
          const head = table.createTHead().insertRow();
          for (const label of cols) {
            const cell = document.createElement('th');
            cell.textContent = label;
            head.append(cell);
          }
          const body = table.createTBody();
          for (let index = 0; index < rows; index += 1) {
            const line = body.insertRow();
            for (const label of cols) line.insertCell().textContent = labels ? `${label} sample value ${index + 1}` : `${label} ${index + 1}`;
          }
          bubble.append(table);
          row.append(bubble);
          fitTables(bubble);
          return bubble;
        };
        const read = (bubble) => {
          const frame = bubble.querySelector('.md-table-frame');
          const wrap = bubble.querySelector('.md-table');
          const table = wrap?.querySelector('table');
          const style = frame ? getComputedStyle(frame) : null;
          const lines = table?.rows || [];
          const lastCell = lines[1]?.cells[lines[1].cells.length - 1];
          const bottomCell = lines[lines.length - 1]?.cells[0];
          return {
            frame: Boolean(frame),
            radius: style?.borderTopLeftRadius || '',
            border: style?.borderTopWidth || '',
            clip: style?.overflow || '',
            fills: [style?.backgroundColor, table ? getComputedStyle(table).backgroundColor : ''],
            frameWidth: frame?.getBoundingClientRect().width || 0,
            tableWidth: table?.getBoundingClientRect().width || 0,
            rowWidth: row.getBoundingClientRect().width,
            scrolls: wrap ? wrap.scrollWidth - wrap.clientWidth > 1 : false,
            edges: table ? {
              headBottom: getComputedStyle(lines[0].cells[0]).borderBottomWidth,
              headLeft: getComputedStyle(lines[0].cells[0]).borderLeftWidth,
              innerRight: getComputedStyle(lines[1].cells[0]).borderRightWidth,
              lastColumn: getComputedStyle(lastCell).borderRightWidth,
              lastRow: getComputedStyle(bottomCell).borderBottomWidth,
            } : null,
          };
        };
        localStorage.setItem('webagent.chat.table-pin', '0');
        const narrow = make(['Element', 'Shows'], 2, false);
        const before = read(narrow);
        applyChatLook(host, { theme: { shape: { radius_px: 24 } } });
        const themed = read(narrow);
        localStorage.setItem('webagent.chat.table-pin', '1');
        const wide = make(columns, 6, true);
        const wideRead = read(wide);
        const strip = wide.querySelector('.md-table > .md-pin-backdrop');
        const pinned = wide.querySelector('.md-table .md-pinned');
        const stripFill = strip ? getComputedStyle(strip).backgroundColor : null;
        const layerFill = strip?.querySelector('.md-pin-layer');
        return {
          before,
          themed,
          wide: wideRead,
          strip: strip ? {
            fill: stripFill,
            layerFill: getComputedStyle(layerFill).backgroundColor,
          } : null,
          pinnedFill: pinned ? getComputedStyle(pinned).backgroundColor : null,
          pinnedImage: pinned ? getComputedStyle(pinned).backgroundImage : null,
          paint,
          overflow: document.documentElement.scrollWidth - document.documentElement.clientWidth,
        };
      }, WIDE_COLUMNS);

      assert.equal(seen.before.frame, true, `the table sits in its rounded frame at ${width}px`);
      assert.equal(seen.before.radius, '16px', `the default corner matches the chat action panels at ${width}px`);
      assert.equal(seen.themed.radius, '24px', `a configured chat theme panel radius sets the table corner at ${width}px`);
      assert.equal(seen.before.border, '1px', `the frame draws the outer edge at ${width}px`);
      assert.equal(seen.before.clip, 'hidden', `the frame clips the grid to its rounded corners at ${width}px`);
      assert.deepEqual(seen.before.fills, ['rgba(0, 0, 0, 0)', 'rgba(0, 0, 0, 0)'],
        `the table paints no fill of its own, so the chat background shows through at ${width}px`);
      assert.deepEqual(seen.before.edges, { headBottom: '1px', headLeft: '0px', innerRight: '1px', lastColumn: '0px', lastRow: '0px' },
        `cells draw only the inner grid lines at ${width}px`);
      assert.ok(Math.abs(seen.before.frameWidth - (seen.before.tableWidth + 2)) <= 1.5,
        `a narrow table keeps its own width inside the frame at ${width}px (${seen.before.frameWidth} vs ${seen.before.tableWidth})`);
      assert.equal(seen.wide.scrolls, true, `a wide table scrolls sideways inside the frame at ${width}px`);
      assert.ok(seen.wide.frameWidth <= seen.wide.rowWidth + 1,
        `the frame stays inside the transcript at ${width}px (${seen.wide.frameWidth} in ${seen.wide.rowWidth})`);
      assert.equal(seen.wide.radius, '24px', `the corner still follows the theme while scrolling at ${width}px`);
      assert.equal(seen.pinnedFill, 'rgba(0, 0, 0, 0)', `pinned cells paint no fill of their own at ${width}px`);
      assert.equal(seen.pinnedImage, 'none', `pinned cells paint no picture of their own at ${width}px`);
      assert.ok(seen.strip, `a pinned column sits over its backdrop strip at ${width}px`);
      assert.equal(seen.strip.fill, seen.paint, `the backdrop strip shows the chat paint at ${width}px`);
      assert.equal(seen.strip.layerFill, seen.paint, `the backdrop layer copies the chat paint at ${width}px`);
      assert.ok(seen.overflow <= 1, `no page sideways overflow at ${width}px (${seen.overflow})`);
      assert.deepEqual(errors, [], `no page errors at ${width}px: ${errors.join(' | ')}`);
      await context.close();
    }
  } finally {
    await browser.close();
    await new Promise((resolve) => server.close(resolve));
  }
});

test('pinned table columns stay covered under chat zoom', async () => {
  const { chromium } = await import(process.env.PLAYWRIGHT_MODULE || 'playwright');
  const { server, origin } = await startServer();
  const browser = await chromium.launch({ headless: true, executablePath: process.env.CHROMIUM_PATH, args: ['--no-sandbox'] });
  try {
    for (const zoom of [0.7, 1.5]) {
      const context = await browser.newContext({ viewport: { width: 1280, height: 900 } });
      const page = await context.newPage();
      const errors = [];
      page.on('pageerror', (error) => errors.push(String(error)));
      page.setDefaultTimeout(8000);

      await page.goto(origin + '/', { waitUntil: 'load' });
      await page.waitForFunction(() => window.ready === true);

      const seen = await page.evaluate(async ({ columns, zoom }) => {
        const inner = document.querySelector('.chat-messages-inner');
        inner.style.setProperty('--v3-chat-zoom', String(zoom));
        const host = document.querySelector('#chat');
        Object.assign(host.style, {
          backgroundColor: 'rgb(244, 232, 208)',
          backgroundImage: 'url("/img/card.svg")',
          backgroundSize: 'cover',
          backgroundPosition: 'center',
          backgroundRepeat: 'no-repeat',
          backgroundOrigin: 'border-box',
        });
        localStorage.setItem('webagent.chat.table-pin', '1');
        const row = document.querySelector('#row');
        const bubble = document.createElement('div');
        bubble.className = 'bubble bubble-agent bubble-md';
        Object.assign(bubble.style, {
          backgroundColor: 'rgba(0, 0, 0, 0)',
          backgroundImage: 'linear-gradient(rgba(255, 255, 255, 0.4), rgba(255, 255, 255, 0.4)), url("/img/bubble.svg")',
          backgroundSize: 'cover, cover',
          backgroundPosition: 'center',
          backgroundRepeat: 'no-repeat',
          backgroundOrigin: 'border-box',
        });
        const table = document.createElement('table');
        const head = table.createTHead().insertRow();
        for (const label of columns) {
          const cell = document.createElement('th');
          cell.textContent = label;
          head.append(cell);
        }
        const body = table.createTBody();
        for (let index = 0; index < 6; index += 1) {
          const line = body.insertRow();
          for (const label of columns) line.insertCell().textContent = `${label} sample value ${index + 1}`;
        }
        bubble.append(table);
        row.append(bubble);
        fitTables(bubble);
        const wrap = bubble.querySelector('.md-table');
        const inspect = () => {
          const strip = wrap.querySelector(':scope > .md-pin-backdrop');
          const cells = [...wrap.querySelectorAll('.md-pinned')];
          const layers = strip ? [...strip.querySelectorAll(':scope > .md-pin-layer')] : [];
          const rect = (node) => {
            const box = node.getBoundingClientRect();
            return { left: box.left, top: box.top, right: box.right, bottom: box.bottom, width: box.width, height: box.height };
          };
          const stripBox = strip ? rect(strip) : null;
          const cellBoxes = cells.map(rect);
          const tableBox = rect(table);
          const same = (node, other) => {
            const a = node.getBoundingClientRect();
            const b = other.getBoundingClientRect();
            return Math.abs(a.left - b.left) <= 0.6 && Math.abs(a.top - b.top) <= 0.6
              && Math.abs(a.width - b.width) <= 0.6 && Math.abs(a.height - b.height) <= 0.6;
          };
          return {
            at: wrap.scrollLeft,
            table: tableBox,
            strip: stripBox,
            head: cellBoxes[0] || null,
            tail: cellBoxes[cellBoxes.length - 1] || null,
            covered: Boolean(stripBox && cellBoxes.length && cellBoxes.every((cell) => cell.left >= stripBox.left - 1 && cell.top >= stripBox.top - 1
              && cell.right <= stripBox.right + 1 && cell.bottom <= stripBox.bottom + 1)),
            layers: layers.map((layer, index) => same(layer, index === 0 ? host : bubble)),
            layerCount: layers.length,
            overflow: document.documentElement.scrollWidth - document.documentElement.clientWidth,
          };
        };
        const before = inspect();
        wrap.scrollLeft = 140;
        wrap.dispatchEvent(new Event('scroll'));
        await new Promise((resolve) => requestAnimationFrame(() => requestAnimationFrame(resolve)));
        return { before, after: inspect() };
      }, { columns: WIDE_COLUMNS, zoom });

      for (const [place, state] of [['before scrolling', seen.before], ['after scrolling', seen.after]]) {
        assert.ok(state.strip, `the backdrop strip exists ${place} at zoom ${zoom}`);
        assert.equal(state.layerCount, 2, `the backdrop has the chat card and bubble picture layers ${place} at zoom ${zoom}`);
        assert.deepEqual(state.layers, [true, true], `the backdrop layers match the chat card and bubble boxes ${place} at zoom ${zoom}`);
        assert.equal(state.covered, true, `the backdrop strip covers every pinned cell including the header ${place} at zoom ${zoom}`);
        assert.ok(Math.abs(state.strip.top - state.table.top) <= 1 && Math.abs(state.strip.height - state.table.height) <= 1,
          `the backdrop strip spans the whole table height ${place} at zoom ${zoom} (${state.strip.height} vs ${state.table.height})`);
        assert.ok(state.overflow <= 1, `no page sideways overflow ${place} at zoom ${zoom} (${state.overflow})`);
      }
      assert.ok(seen.after.at > 0, `the table scrolls sideways at zoom ${zoom} (${seen.after.at})`);
      assert.ok(seen.before.head && seen.after.head && seen.after.tail, `the header and last pinned cells exist at zoom ${zoom}`);
      assert.deepEqual(errors, [], `no page errors at zoom ${zoom}: ${errors.join(' | ')}`);
      await context.close();
    }
  } finally {
    await browser.close();
    await new Promise((resolve) => server.close(resolve));
  }
});

test('pinned table columns keep the chat card and agent bubble background pictures', async () => {
  const { chromium } = await import(process.env.PLAYWRIGHT_MODULE || 'playwright');
  const { server, origin } = await startServer();
  const browser = await chromium.launch({ headless: true, executablePath: process.env.CHROMIUM_PATH, args: ['--no-sandbox'] });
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

      await page.goto(origin + '/', { waitUntil: 'load' });
      await page.waitForFunction(() => window.ready === true);
      if (light) await page.evaluate(() => document.body.classList.add('light-mode'));

      const seen = await page.evaluate(async (columns) => {
        const host = document.querySelector('#chat');
        const messages = document.querySelector('.chat-messages');
        const spacer = document.querySelector('#spacer');
        const row = document.querySelector('#row');
        spacer.style.height = '140px';
        const cardPaint = {
          backgroundColor: 'rgb(244, 232, 208)',
          backgroundImage: 'url("/img/card.svg")',
          backgroundSize: 'cover',
          backgroundPosition: 'center',
          backgroundRepeat: 'no-repeat',
          backgroundOrigin: 'border-box',
        };
        const bubblePaint = {
          backgroundColor: 'rgba(0, 0, 0, 0)',
          backgroundImage: 'linear-gradient(rgba(255, 255, 255, 0.4), rgba(255, 255, 255, 0.4)), url("/img/bubble.svg")',
          backgroundSize: 'cover, cover',
          backgroundPosition: 'center',
          backgroundRepeat: 'no-repeat',
          backgroundOrigin: 'border-box',
        };
        Object.assign(host.style, cardPaint);
        localStorage.setItem('webagent.chat.table-pin', '1');
        const bubble = document.createElement('div');
        bubble.className = 'bubble bubble-agent bubble-md';
        const table = document.createElement('table');
        const head = table.createTHead().insertRow();
        for (const label of columns) {
          const cell = document.createElement('th');
          cell.textContent = label;
          head.append(cell);
        }
        const body = table.createTBody();
        for (let index = 0; index < 6; index += 1) {
          const line = body.insertRow();
          for (const label of columns) line.insertCell().textContent = `${label} sample value ${index + 1}`;
        }
        bubble.append(table);
        row.append(bubble);
        fitTables(bubble);
        const wrap = bubble.querySelector('.md-table');
        const frame = bubble.querySelector('.md-table-frame');
        const props = ['backgroundColor', 'backgroundImage', 'backgroundSize', 'backgroundPosition', 'backgroundRepeat', 'backgroundOrigin', 'backgroundClip', 'borderRadius'];
        const same = (node, other) => {
          const a = node.getBoundingClientRect();
          const b = other.getBoundingClientRect();
          return Math.abs(a.left - b.left) <= 0.6 && Math.abs(a.top - b.top) <= 0.6
            && Math.abs(a.width - b.width) <= 0.6 && Math.abs(a.height - b.height) <= 0.6;
        };
        const layersOf = () => {
          const strip = wrap.querySelector(':scope > .md-pin-backdrop');
          const layers = strip ? [...strip.querySelectorAll(':scope > .md-pin-layer')] : [];
          return { strip, layers };
        };
        const readLayers = (nodes) => {
          const { strip, layers } = layersOf();
          return {
            strip: Boolean(strip),
            overflow: strip ? getComputedStyle(strip).overflow : '',
            pinnedFill: getComputedStyle(bubble.querySelector('.md-pinned')).backgroundColor,
            count: layers.length,
            matches: layers.map((layer, index) => {
              const source = nodes[index];
              const from = getComputedStyle(source);
              const to = getComputedStyle(layer);
              return {
                box: same(layer, source),
                style: props.every((name) => from[name] === to[name]),
                image: to.backgroundImage,
              };
            }),
            covered: (() => {
              const cell = bubble.querySelector('.md-pinned').getBoundingClientRect();
              const box = strip?.getBoundingClientRect();
              return Boolean(box && cell.left >= box.left - 1 && cell.top >= box.top - 1
                && cell.right <= box.right + 1 && cell.bottom <= box.bottom + 1);
            })(),
          };
        };
        // The chat card alone carries a picture behind the transparent agent bubble.
        const cardOnly = readLayers([host]);
        // A picture on the agent bubble paints over the card picture and its fill.
        Object.assign(bubble.style, bubblePaint);
        wrap.dispatchEvent(new Event('scroll'));
        const images = readLayers([host, bubble]);
        messages.scrollTop = 50;
        await new Promise((resolve) => requestAnimationFrame(() => requestAnimationFrame(resolve)));
        const scrolled = {
          at: messages.scrollTop,
          fits: layersOf().layers.map((layer, index) => same(layer, index === 0 ? host : bubble)),
          images: layersOf().layers.map((layer) => getComputedStyle(layer).backgroundImage),
        };
        return {
          cardOnly,
          images,
          scrolled,
          stripZ: getComputedStyle(layersOf().strip).zIndex,
          cellZ: getComputedStyle(bubble.querySelector('.md-pinned')).zIndex,
          frameClip: getComputedStyle(frame).overflow,
        };
      }, WIDE_COLUMNS);

      assert.equal(seen.cardOnly.count, 1, `a card picture behind the table gives one backdrop layer at ${width}px`);
      assert.deepEqual(seen.cardOnly.matches[0], { box: true, style: true, image: 'url("' + origin + '/img/card.svg")' },
        `the card layer matches the chat card box and picture at ${width}px`);
      assert.equal(seen.images.count, 2, `a bubble picture over the card picture gives two backdrop layers at ${width}px`);
      assert.deepEqual(seen.images.matches.map(({ box, style }) => ({ box, style })), [{ box: true, style: true }, { box: true, style: true }],
        `chat card and bubble layers match their boxes and pictures at ${width}px`);
      assert.ok(seen.images.matches[1].image.includes('/img/bubble.svg'), `the bubble picture is in the top layer at ${width}px`);
      assert.equal(seen.images.overflow, 'hidden', `the backdrop strip clips its layers to the pinned columns at ${width}px`);
      assert.equal(seen.images.pinnedFill, 'rgba(0, 0, 0, 0)', `pinned cells stay transparent over their backdrop at ${width}px`);
      assert.equal(seen.images.covered, true, `the backdrop strip covers the pinned cell at ${width}px`);
      assert.ok(Number(seen.stripZ) < Number(seen.cellZ), `the backdrop strip paints below the pinned cells at ${width}px`);
      assert.equal(seen.frameClip, 'hidden', `the frame clips the backdrop strip to its rounded corners at ${width}px`);
      assert.ok(seen.scrolled.at > 0, `the fixture transcript scrolls at ${width}px`);
      assert.deepEqual(seen.scrolled.fits, [true, true],
        `the card picture stays on the card and the bubble picture stays on the bubble after a transcript scroll at ${width}px`);
      assert.deepEqual(errors, [], `no page errors at ${width}px: ${errors.join(' | ')}`);
      await context.close();
    }
  } finally {
    await browser.close();
    await new Promise((resolve) => server.close(resolve));
  }
});
