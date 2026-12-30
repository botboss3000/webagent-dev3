// Browser fixture: the composer's divider line and the bar it sits on. The line is part of the bar
// unit (composer.js renderComposer, composer.css), so its bottom edge meets the bar's top edge
// with no strip of transcript between them, at any divider inset, and the band above the line
// keeps the zones' 4 px gap.
import test from 'node:test';
import assert from 'node:assert/strict';
import { createServer } from 'node:http';
import { readFile } from 'node:fs/promises';
import { fileURLToPath } from 'node:url';
import path from 'node:path';

const WEB = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '../..');
const { chromium } = await import(process.env.PLAYWRIGHT_MODULE || 'playwright');

const PAGE = `<!doctype html><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1">
<link rel="stylesheet" href="/web/shell/tokens.css"><link rel="stylesheet" href="/web/chat/chat.css">
<link rel="stylesheet" href="/web/chat/composer/composer.css"><link rel="stylesheet" href="/web/chat/composer-above.css">
<link rel="stylesheet" href="/web/components/control-box/control-box.css">
<body style="margin:0;background:#ffe1ec"><div class="chat-surface" style="width:620px;height:420px"><div id="composer"></div></div>
<script type="module">import { mountComposer } from '/web/chat/composer/composer.js'; window.mountComposer = mountComposer; window.ready = true;</script>`;

// The resolved chat-footer.json of a docked template (Halftone Paper Co. in light): a 2 px ink
// line, white bar flush to the card, filled field and flat Send.
const FOOTER = (inset) => ({
  bar_shape: 'docked',
  divider: { inset_px: inset, surface: { border_style: 'solid', border_tone: { light: '#121212', dark: '#ffe1ec' }, border_width_px: 2 } },
  surface: { style: 'flat', fill: { light: '#ffffff', dark: '#121212' }, ink: { light: '#121212', dark: '#ffe1ec' }, border_width_px: 0, elevation: 0, margin_px: 0, padding_px: 8 },
  controls: {
    input: { field_style: 'filled', surface: { fill: { light: '#f6f6f6', dark: '#222222' }, radius_px: 2 } },
    send: { icon: 'plane', surface: { border_width_px: 0, fill: { light: '#121212', dark: '#ff3d7f' }, ink: { light: '#ffffff', dark: '#121212' }, radius_px: 2, style: 'flat' } },
  },
  idle: { rows: { 1: { left: [], center: ['input'], right: ['send'] } } },
  compact: { rows: { 1: { left: [], center: ['input'], right: ['send'] } } },
  primary: { rows: { 1: { left: [], center: ['input'], right: ['send'] } } },
});
const INSETS = { 'fixture-docked': 0, 'fixture-inset': 10 };
const SCROLL_STAGE = { above: { rows: { 1: { controls: ['attach', 'mode', 'models', 'chat-options', 'mic', 'stop', 'new-session', 'agent-avatar', 'agent-name'], wrap: 'scroll', align: 'start' } } },
  rows: { 1: { left: [], center: ['input'], right: ['send'] } } };
const SCROLL_FOOTER = { ...FOOTER(0), idle: SCROLL_STAGE, compact: SCROLL_STAGE, primary: SCROLL_STAGE };

const server = createServer(async (request, response) => {
  const url = new URL(request.url, 'http://127.0.0.1');
  if (url.pathname === '/') { response.writeHead(200, { 'content-type': 'text/html' }); return response.end(PAGE); }
  if (url.pathname === '/config/web/styles.json') { response.writeHead(200, { 'content-type': 'application/json' }); return response.end(JSON.stringify({ styles: { flat: { elevation: 0 } } })); }
  if (url.pathname === '/config/web/chat/chat-footer.json') {
    response.writeHead(200, { 'content-type': 'application/json' });
    const agent = url.searchParams.get('agent');
    return response.end(JSON.stringify(agent === 'scroll' ? SCROLL_FOOTER : FOOTER(INSETS[agent] ?? 0)));
  }
  try {
    const file = path.resolve(WEB, '.' + url.pathname.replace(/^\/web/, ''));
    if (!file.startsWith(WEB + path.sep)) throw Error('outside');
    const body = await readFile(file);
    response.writeHead(200, { 'content-type': file.endsWith('.css') ? 'text/css' : 'text/javascript' });
    response.end(body);
  } catch { response.writeHead(404); response.end(''); }
});
await new Promise((resolve) => server.listen(0, '127.0.0.1', resolve));
const browser = await chromium.launch({ headless: true, executablePath: process.env.CHROMIUM_PATH, args: ['--no-sandbox'] });
test.after(async () => { await browser.close(); await new Promise((resolve) => server.close(resolve)); });

const mount = (page, agent) => page.evaluate(async (agent) => {
  const host = document.getElementById('composer');
  await window.mountComposer(host, 'desktop', agent);
  // A visible band above the bar, as the suggestion chips and the progress note make.
  const above = host.querySelector('.composer-zone-above');
  above.hidden = false;
  const row = document.createElement('div');
  row.className = 'composer-zone-row';
  row.style.height = '12px';
  above.append(row);
  const rect = (node) => {
    if (!node) return null;
    const r = node.getBoundingClientRect();
    return { top: r.top, bottom: r.bottom, left: r.left, right: r.right, width: r.width };
  };
  return {
    shape: host.querySelector('.composer-surface').dataset.shape,
    composer: rect(document.getElementById('composer')),
    surface: rect(host.querySelector('.composer-surface')),
    divider: rect(host.querySelector('.composer-divider')),
    above: rect(host.querySelector('.composer-zone-above')),
  };
}, agent);

test('the divider line sits on the bar top edge at any inset, and the band above keeps its gap', async () => {
  const page = await browser.newPage({ viewport: { width: 800, height: 600 } });
  await page.goto(`http://127.0.0.1:${server.address().port}/`);
  await page.waitForFunction(() => window.ready === true);
  for (const [agent, inset] of Object.entries(INSETS)) {
    const at = await mount(page, agent);
    assert.equal(at.shape, 'docked', `${agent}: docked bar`);
    assert.ok(at.divider && at.surface && at.above, `${agent}: divider, bar and band rendered`);
    assert.ok(Math.abs(at.composer.width - 620) <= 1, `${agent}: the docked bar spans the card (${at.composer.width}px)`);
    assert.ok(Math.abs(at.surface.top - at.divider.bottom) <= 0.5, `${agent}: the line ends at ${at.divider.bottom}, the bar starts at ${at.surface.top}`);
    assert.ok(Math.abs(at.divider.left - (at.composer.left + inset)) <= 1, `${agent}: the line starts ${at.divider.left - at.composer.left}px in, not ${inset}px`);
    assert.ok(Math.abs(at.divider.right - (at.composer.right - inset)) <= 1, `${agent}: the line ends ${at.composer.right - at.divider.right}px in, not ${inset}px`);
    assert.ok(Math.abs((at.divider.top - at.above.bottom) - 4) <= 1, `${agent}: the band above sits ${at.divider.top - at.above.bottom}px above the line, not 4px`);
  }
  await page.close();
});

test('a scrolling row above the composer bar uses the shared carousel and stays inside the page', async () => {
  const page = await browser.newPage({ viewport: { width: 360, height: 700 } });
  await page.goto(`http://127.0.0.1:${server.address().port}/`);
  await page.waitForFunction(() => window.ready === true);
  await page.evaluate(async () => {
    document.querySelector('.chat-surface').style.width = '260px';
    await window.mountComposer(document.getElementById('composer'), 'desktop', 'scroll');
  });
  const row = '.composer-zone-above .composer-zone-row[data-wrap="scroll"]';
  await page.waitForSelector(row);
  await page.waitForFunction((row) => {
    const line = document.querySelector(row);
    return line && line.parentElement.classList.contains('carousel-host') && line.scrollWidth > line.clientWidth + 1
      && !line.parentElement.querySelector('.carousel-chevron-right')?.hidden;
  }, row);
  const seen = await page.evaluate((row) => {
    const line = document.querySelector(row), host = line.parentElement;
    return { carousel: line.classList.contains('carousel'), host: host.classList.contains('carousel-host'),
      fadeRight: line.classList.contains('carousel-fade-right'), buttons: host.querySelectorAll('.carousel-chevron').length,
      inside: [...host.querySelectorAll('.carousel-chevron')].some((button) => line.contains(button)),
      page: document.documentElement.scrollWidth <= innerWidth };
  }, row);
  assert.deepEqual(seen, { carousel: true, host: true, fadeRight: true, buttons: 2, inside: false, page: true });
  await page.evaluate((row) => document.querySelector(row).parentElement.querySelector('.carousel-chevron-right').click(), row);
  await page.waitForFunction((row) => document.querySelector(row).scrollLeft > 0, row);
  await page.close();
});
