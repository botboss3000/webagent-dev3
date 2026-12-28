// Chat options rows at desktop and phone widths: rows stay inside the panel, long labels and
// values wrap in their columns instead of being clipped, chevrons stay visible, and a panel
// shorter than its rows scrolls to the last row. Checked in dark and light themes.

import http from 'node:http';
import fs from 'node:fs/promises';
import path from 'node:path';
import assert from 'node:assert/strict';
const { chromium } = await import(process.env.PLAYWRIGHT_MODULE || 'playwright');
const root = path.resolve(new URL('../../../..', import.meta.url).pathname);
const TYPES = { '.css': 'text/css; charset=utf-8', '.js': 'text/javascript; charset=utf-8' };
const server = http.createServer(async (req, res) => {
  try {
    const url = new URL(req.url, 'http://localhost');
    if (url.pathname === '/') {
      res.setHeader('content-type', 'text/html');
      res.end('<!doctype html><meta name="viewport" content="width=device-width,initial-scale=1"><link rel="stylesheet" href="/web/shell/tokens.css"><link rel="stylesheet" href="/web/shell/shell.css"><link rel="stylesheet" href="/web/chat/widget/window.css"><link rel="stylesheet" href="/web/components/shelf/shelf.css"><link rel="stylesheet" href="/web/chat/chat.css"><link rel="stylesheet" href="/web/chat/panels/panels.css"><body style="margin:0;height:100vh"></body>');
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

const ROWS = [
  { label: 'Attach files' },
  { label: 'Mode', value: 'Plan', chevron: true },
  { label: 'Model', value: 'opencode/deepseek-v4.1-flash · high', chevron: true },
  { label: 'Tasks' },
  { label: 'Issues tracker' },
  { label: 'Main Notes', value: '17' },
  { label: 'Context', value: '70,755/256,000', chevron: true },
  { label: 'A long chat option label', value: 'a-very-long-unbroken-value-without-any-spaces-1234567890', chevron: true },
  { label: 'Chat configurator', chevron: true },
];

async function open(page, mobile) {
  await page.evaluate(async ({ mobile, rows }) => {
    const { openOptionsPanel, optionRow } = await import('/web/chat/controls/chat-options/panel.js');
    document.body.innerHTML = `<div class="chat-surface" data-chat-mount data-session="s1" data-profile="${mobile ? 'mobile' : 'desktop'}" style="position:relative;height:100%"><div id="composer" style="position:absolute;bottom:8px;left:8px"><button id="open">Chat options</button></div></div>`;
    window.panel = await openOptionsPanel({
      anchor: document.querySelector('#open'), label: 'Chat options',
      build: async () => rows.map((row) => optionRow({ ...row, onClick: () => {} })),
    });
  }, { mobile, rows: ROWS });
  await page.waitForTimeout(400);
}

async function geometry(page) {
  return page.evaluate(() => {
    const contents = document.querySelector('.chat-options-panel');
    const panel = contents.closest('.chat-options-sheet, .popover');
    const view = panel.querySelector('.chat-options-view');
    const bounds = panel.getBoundingClientRect();
    return {
      viewport: { width: innerWidth, height: innerHeight },
      pageOverflow: document.documentElement.scrollWidth > innerWidth + 1,
      panelInside: bounds.left >= 0 && bounds.right <= innerWidth + 1 && bounds.top >= 0 && bounds.bottom <= innerHeight + 1,
      panelScroll: panel.scrollWidth - panel.clientWidth,
      viewScroll: view.scrollWidth - view.clientWidth,
      background: getComputedStyle(panel).backgroundColor,
      rows: [...panel.querySelectorAll('.chat-options-row')].map((row) => {
        const label = row.querySelector('.chat-options-row-label');
        const value = row.querySelector('.chat-options-row-value');
        const chevron = row.querySelector('.chat-options-row-chevron');
        const rowBox = row.getBoundingClientRect();
        const valueBox = value.getBoundingClientRect();
        const chevronBox = chevron?.getBoundingClientRect();
        return {
          label: label.textContent,
          valueText: value.textContent,
          rowInside: rowBox.left >= bounds.left - 0.5 && rowBox.right <= bounds.right + 0.5,
          rowScroll: row.scrollWidth - row.clientWidth,
          labelFits: label.scrollWidth <= label.clientWidth + 1 && label.scrollHeight <= label.clientHeight + 1,
          valueFits: value.scrollWidth <= value.clientWidth + 1 && value.scrollHeight <= value.clientHeight + 1,
          valueInside: valueBox.right <= bounds.right - 6.5 && valueBox.left >= bounds.left + 6,
          chevron: chevron ? {
            visible: chevronBox.width > 0 && chevronBox.height > 0,
            inside: chevronBox.right <= bounds.right - 6.5 && chevronBox.left >= bounds.left,
          } : null,
        };
      }),
    };
  });
}

function checkGeometry(snapshot, where) {
  assert.equal(snapshot.pageOverflow, false, where + ': the page has no horizontal overflow');
  assert.equal(snapshot.panelInside, true, where + ': the panel stays inside the viewport');
  assert.ok(snapshot.panelScroll <= 1, where + ': the panel has no horizontal overflow (' + snapshot.panelScroll + 'px)');
  assert.ok(snapshot.viewScroll <= 1, where + ': the rows view has no horizontal overflow (' + snapshot.viewScroll + 'px)');
  assert.equal(snapshot.rows.length, ROWS.length, where + ': every row is drawn');
  for (let index = 0; index < snapshot.rows.length; index += 1) {
    const row = snapshot.rows[index];
    const expected = ROWS[index];
    const name = where + ' "' + row.label + '"';
    assert.equal(row.valueText, expected.value || '', name + ': full value text is present');
    assert.ok(row.rowInside, name + ': the row stays inside the panel');
    assert.ok(row.rowScroll <= 1, name + ': the row does not overflow (' + row.rowScroll + 'px)');
    assert.ok(row.labelFits, name + ': the label is not clipped');
    assert.ok(row.valueFits, name + ': the value is not clipped');
    assert.ok(row.valueInside, name + ': the value stays inside the panel padding');
    if (expected.chevron) {
      assert.ok(row.chevron?.visible, name + ': the chevron is visible');
      assert.ok(row.chevron?.inside, name + ': the chevron stays inside the panel');
    } else {
      assert.equal(row.chevron, null, name + ': no chevron on a plain row');
    }
  }
}

async function checkScrolls(page, where) {
  const state = await page.evaluate(() => {
    const contents = document.querySelector('.chat-options-panel');
    const panel = contents.closest('.chat-options-sheet, .popover');
    const sheet = panel.classList.contains('chat-options-sheet');
    const scroller = sheet ? panel.querySelector('.chat-options-sheet-body') : panel;
    return { overflowY: getComputedStyle(scroller).overflowY, canScroll: scroller.scrollHeight > scroller.clientHeight + 1 };
  });
  assert.match(state.overflowY, /auto|scroll/, where + ': the panel scrolls vertically');
  assert.equal(state.canScroll, true, where + ': content taller than the panel has a scroll range');
  await page.evaluate(() => {
    const contents = document.querySelector('.chat-options-panel');
    const panel = contents.closest('.chat-options-sheet, .popover');
    const sheet = panel.classList.contains('chat-options-sheet');
    const scroller = sheet ? panel.querySelector('.chat-options-sheet-body') : panel;
    scroller.scrollTop = scroller.scrollHeight;
  });
  await page.waitForTimeout(60);
  const reach = await page.evaluate(() => {
    const contents = document.querySelector('.chat-options-panel');
    const panel = contents.closest('.chat-options-sheet, .popover');
    const sheet = panel.classList.contains('chat-options-sheet');
    const scroller = sheet ? panel.querySelector('.chat-options-sheet-body') : panel;
    const rows = panel.querySelectorAll('.chat-options-row');
    const last = rows[rows.length - 1].getBoundingClientRect();
    const clip = scroller.getBoundingClientRect();
    return { scrolled: scroller.scrollTop > 0, inside: last.top >= clip.top - 1 && last.bottom <= clip.bottom + 1 };
  });
  assert.deepEqual(reach, { scrolled: true, inside: true }, where + ': the last row is reachable');
}

let browser;
try {
  browser = await chromium.launch({ headless: true, executablePath: process.env.CHROMIUM_PATH, args: ['--no-sandbox'] });
  const cases = [
    ['desktop', { width: 1280, height: 360 }, false],
    ['phone narrow', { width: 360, height: 420 }, true],
    ['phone wide', { width: 412, height: 420 }, true],
  ];
  for (const [name, viewport, mobile] of cases) {
    const page = await browser.newPage({ viewport, reducedMotion: 'reduce' });
    page.setDefaultTimeout(6000);
    await page.goto('http://127.0.0.1:' + server.address().port + '/');
    await open(page, mobile);
    const dark = await geometry(page);
    checkGeometry(dark, name + ' dark');
    await page.evaluate(() => document.body.classList.add('light-mode'));
    await page.waitForTimeout(80);
    const light = await geometry(page);
    checkGeometry(light, name + ' light');
    assert.notEqual(light.background, dark.background, name + ': light mode repaints the panel');
    await checkScrolls(page, name);
    await page.close();
  }
  console.log('chat options wrap: ok');
} finally {
  await browser?.close();
  server.close();
}
