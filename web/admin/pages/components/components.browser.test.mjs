// Browser fixture for the administrator Components page: the category list must offer the
// three groups of components and the chat's parts, and each row must open a subpage with that category's specimens.

import test from 'node:test';
import {brand} from '../../../shared-assets/brand/brand.js';
import assert from 'node:assert/strict';
import { createServer } from 'node:http';
import { readFile } from 'node:fs/promises';
import { fileURLToPath } from 'node:url';
import path from 'node:path';

const HERE = path.dirname(fileURLToPath(import.meta.url));
// The card count comes from the inventory itself, so adding a component needs no edit here.
const { components, chatComponents } = await import('../../../components/components.js');
// The surface styles card is drawn by the page itself, so it is one more than the inventory.
const CARDS = components.length + chatComponents.length + 1;
const WEB = path.resolve(HERE, '../../..');
// The recipes the fixture server answers with, copied from config/web/styles.json: the card must
// paint every recipe the config names, and the fixture must not depend on the live config file.
const STYLES_DOC = {
  styles: {
    flat: { elevation: 0 },
    raised: { fill: 'elev', elevation: 2, highlight: 'top' },
    floating: { fill: 'elev', elevation: 3, border: 'hairline', highlight: 'top' },
    glass: { fill_alpha: 0.5, backdrop: { blur_px: 8, saturate: 1.4 }, elevation: 2, bevel_px: 4 },
    glass_strong: { fill_alpha: 0.75, backdrop: { blur_px: 16, saturate: 1.2 }, elevation: 2, bevel_px: 4 },
  },
};
const STYLES = Object.keys(STYLES_DOC.styles);

const TYPES = {
  '.html': 'text/html; charset=utf-8',
  '.css': 'text/css; charset=utf-8',
  '.js': 'text/javascript; charset=utf-8',
  '.mjs': 'text/javascript; charset=utf-8',
  '.json': 'application/json; charset=utf-8',
  '.svg': 'image/svg+xml',
};

// The shell's primitive stylesheets, exactly as the standalone gallery page links them.
const PRIMITIVES = [
  'badge/badge.css', 'button/button.css', 'card/card.css', 'grid/grid.css',
  'list/list.css', 'scrollbars/scrollbars.css',
  'refresh/refresh.css', 'control-box/control-box.css', 'press/press.css',
];

const FIXTURE = `<!DOCTYPE html>
<html lang="en"><head><meta charset="utf-8">
<title>Components page fixture</title>
<link rel="stylesheet" href="/web/shell/tokens.css">
${PRIMITIVES.map((name) => `<link rel="stylesheet" href="/web/components/${name}">`).join('\n')}
</head><body><div id="mount"></div></body></html>`;

function startServer() {
  const server = createServer(async (request, response) => {
    const url = new URL(request.url, 'http://127.0.0.1');
    const send = (status, body, type = 'application/json; charset=utf-8') => {
      response.writeHead(status, { 'content-type': type, 'cache-control': 'no-store' });
      response.end(body);
    };
    if (url.pathname === '/api/v3/auth/me') {
      return send(200, JSON.stringify({ is_admin: true, user_id: 'fixture', csrf_token: 'fixture' }));
    }
    if (url.pathname === '/fixture.html') return send(200, FIXTURE, TYPES['.html']);
    if (url.pathname === '/config/web/styles.json') return send(200, JSON.stringify(STYLES_DOC));
    if (!url.pathname.startsWith('/web/') && url.pathname !== '/app') return send(404, '{"error":"not found"}');
    // As the real server: the app's own page has one address, /app.
    if (url.pathname === '/web/index.html') return send(404, '{"error":"not found"}');
    const file = path.join(WEB, url.pathname === '/app' ? 'index.html' : url.pathname.slice('/web/'.length));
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

test('the Components page opens each category as its own subpage', async () => {
  const { chromium } = await import(process.env.PLAYWRIGHT_MODULE || 'playwright');
  const { server, origin } = await startServer();
  const browser = await chromium.launch({
    headless: true,
    executablePath: process.env.CHROMIUM_PATH,
    args: ['--no-sandbox'],
  });
  try {
    for (const [width, light] of [[1280, false], [390, false], [390, true]]) {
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
      await page.evaluate(async () => {
        const { start } = await import('/web/admin/pages/components/page.js');
        await start(document.getElementById('mount'));
      });

      const rows = await page.$$eval('.spl-row[data-register-for]', (nodes) => nodes.map((node) => ({
        id: node.dataset.registerFor,
        title: node.querySelector('.spl-title')?.textContent,
        hint: node.querySelector('.spl-hint')?.textContent,
      })));
      assert.deepEqual(rows.map((row) => row.id), ['blocks', 'features', 'behaviours', 'chat-controls', 'chat-panels', 'outside-agents'], `six categories at ${width}px`);
      assert.deepEqual(rows.map((row) => row.title), ['Building blocks', 'Full features', 'Behaviours', 'Chat controls and elements', 'Chat action panels', 'Connecting outside agents'], 'the rows name the kinds of feature');
      assert.match(rows[0].hint, /^\d+ parts every page/, 'the building blocks row counts its cards');
      assert.match(rows[3].hint, /^\d+ composer, header and message parts/, 'the chat controls row counts its cards');

      const open = async (id, selector) => {
        await page.click(`.spl-row[data-register-for="${id}"]`);
        await page.waitForSelector(`.spl-detail:not([hidden]) ${selector}`);
      };
      const back = async () => {
        await page.click('.spl-back');
        await page.waitForFunction(() => document.querySelector('.spl-detail')?.hidden === true);
      };

      // Every category's specimens are mounted before the list is drawn.
      assert.equal(await page.$$eval('.spl-anchors .gallery-card', (nodes) => nodes.length), CARDS, 'every frame and chat card is mounted');

      // The page's own field sits above the list; the page-search specimen card draws another one.
      assert.equal(await page.$$eval('.gallery-page > .page-search', (nodes) => nodes.length), 1, 'the page has one search field above the list');
      const searchState = () => page.evaluate(() => {
        const results = document.querySelector('.gallery-page > .page-search-results');
        const list = document.querySelector('.gallery-page > .spl-shell');
        const cards = [...(results?.querySelectorAll('.page-search-matches > *') || [])];
        return {
          hidden: results?.hidden ?? null,
          status: results?.querySelector('.page-search-status')?.textContent || '',
          matches: cards.map((node) => node.dataset.component || node.dataset.panel || ''),
          moved: cards.length,
          listHidden: list?.hasAttribute('data-search-hidden') ?? null,
        };
      });

      let found = await searchState();
      assert.equal(found.listHidden, false, 'the category list shows with no query');
      assert.equal(found.moved, 0, 'no card is a result before a query');

      await page.fill('.gallery-page > .page-search .search-field-input', 'zzz-no-such-component');
      found = await searchState();
      assert.equal(found.hidden, false, 'the result area shows while a query is present');
      assert.equal(found.moved, 0, 'a query matching nothing shows no container');
      assert.equal(found.status, 'No results for "zzz-no-such-component"', 'the field reports that nothing matched');
      assert.equal(found.listHidden, true, 'the category list steps aside while results show');

      await page.fill('.gallery-page > .page-search .search-field-input', 'Subpage');
      found = await searchState();
      assert.ok(found.matches.includes('subpage-list'), 'the matching card itself is shown as the result');
      assert.ok(found.matches.every((id) => id), 'every result is a card or panel, not a category row');

      await page.fill('.gallery-page > .page-search .search-field-input', '');
      found = await searchState();
      assert.equal(found.hidden, true, 'clearing closes the results');
      assert.equal(found.moved, 0, 'clearing empties the result list');
      assert.equal(found.listHidden, false, 'clearing shows the category list again');
      assert.equal(await page.$$eval('.spl-anchors .gallery-card', (nodes) => nodes.length), CARDS, 'every card returns to where it was mounted');

      // A back press inside the 220ms slide is honoured when it ends, not dropped.
      await page.evaluate(() => {
        document.querySelector('.spl-row[data-register-for="chat-controls"]').click();
        document.querySelector('.spl-back').click();
      });
      await page.waitForFunction(() => document.querySelector('.spl-detail')?.hidden === true);
      assert.equal(await page.$eval('.spl-menu', (menu) => menu.hidden), false, 'the list returns after a back press inside the opening slide');

      // Building blocks: the standard ones by name; a finished piece built on one is a feature.
      await open('blocks', '.gallery-card');
      const blocks = await page.$$eval('.spl-detail-body .gallery-grid > *', (nodes) => nodes.map((node) => node.dataset.component || 'heading'));
      for (const id of ['card', 'list', 'popover', 'config-controls', 'search-field']) assert.ok(blocks.includes(id), id + ' is a building block');
      assert.ok(!blocks.includes('session-menu') && !blocks.includes('heading'), 'nothing waits to be merged');
      const block = (id) => page.locator(`.spl-detail-body .gallery-card[data-component="${id}"]`);
      assert.match(await block('button').innerText(), /Options: Outlined, primary/);
      // Where each is used comes from the app's own files once the cards are in view.
      await block('popover').locator('.gallery-places').waitFor();
      const chat = block('popover').locator('.gallery-places a', { hasText: 'Chat' }).first();
      assert.equal(await chat.getAttribute('href'), '/app#/chat', 'a part of the app links to itself');
      const popoverUse = await page.locator('.spl-detail:not([hidden]) [data-component="popover"]').innerText();
      assert.match(popoverUse, /Agent settings/, 'pages reached only from the app\'s own page are counted');
      assert.doesNotMatch(popoverUse, /may be incomplete/, 'every starting page is read');
      await block('popover').locator('.gallery-files summary').click();
      assert.match(await block('popover').locator('.gallery-files').innerText(), /web\/chat\/controls\/mode\/mode\.js/, 'the files are listed');
      assert.equal(await page.locator('.spl-detail-body').getByText('checking the app…').count(), 0, 'every card is filled in');
      if (process.env.SHOTS) await page.screenshot({ path: `${process.env.SHOTS}/blocks-${width}-${light ? 'light' : 'dark'}.png` });
      await back();
      await open('behaviours', '.gallery-card[data-component="press"]');
      await back();

      // Chat controls and elements get their own subpage.
      await open('chat-controls', '.gallery-card');
      const controls = await page.$$eval('.spl-detail-body .gallery-card', (nodes) => nodes.map((node) => node.dataset.component));
      assert.ok(controls.includes('send') && controls.includes('typing-ellipsis'), 'the chat control cards are in their own subpage');

      // The chat table is one of those parts: its sample draws with the chat's table frame and styles.
      assert.ok(controls.includes('table'), 'the chat table card is in its own subpage');
      await page.waitForFunction(() => {
        const frame = document.querySelector('.spl-detail-body .gallery-card[data-component="table"] .md-table-frame');
        return frame && getComputedStyle(frame).borderTopWidth === '1px';
      });
      const tableLook = await page.evaluate(() => {
        const card = document.querySelector('.spl-detail-body .gallery-card[data-component="table"]');
        const frame = card.querySelector('.md-table-frame');
        const grid = frame.querySelector('table');
        return {
          radius: getComputedStyle(frame).borderTopLeftRadius,
          fills: [getComputedStyle(frame).backgroundColor, getComputedStyle(grid).backgroundColor],
          headers: grid.querySelectorAll('th').length,
          rows: grid.querySelectorAll('tbody tr').length,
        };
      });
      assert.equal(tableLook.radius, '16px', 'the table specimen takes the default chat panel corner');
      assert.deepEqual(tableLook.fills, ['rgba(0, 0, 0, 0)', 'rgba(0, 0, 0, 0)'], 'the table specimen paints no fill of its own');
      assert.deepEqual([tableLook.headers, tableLook.rows], [2, 2], 'the table specimen shows its header and rows');

      // The surface styles card comes first and lists every recipe beside the coded default row.
      await page.waitForSelector('.spl-detail:not([hidden]) .g-surface-stage');
      const surface = await page.evaluate(() => {
        const card = document.querySelector('.spl-detail-body .gallery-card[data-component="surface-styles"]');
        const groups = [...card.querySelectorAll('.g-surface-stage > .g-surface-group:not(.g-surface-play)')];
        const play = card.querySelector('.g-surface-play');
        const rows = [...groups[1].querySelectorAll('.g-surface-row')];
        const name = (row) => row.querySelector('.g-surface-name').textContent;
        const read = () => ({
          controls: play.querySelectorAll('.cpp-control').length,
          playShapes: play.querySelectorAll('.g-surface-shape').length,
          blur: getComputedStyle(play.querySelector('.g-surface-composer')).backdropFilter,
          json: play.querySelector('.g-surface-json').textContent,
        });
        const before = read();
        const blur = play.querySelector('[data-lever="blur"]');
        blur.value = '16';
        blur.dispatchEvent(new Event('input', { bubbles: true }));
        const after = read();
        // A choice lever is the app's dropdown: pressing it opens the floating list, a pick sets it.
        const border = play.querySelector('[data-lever="border"]');
        border.dispatchEvent(new MouseEvent('mousedown', { bubbles: true, cancelable: true, button: 0 }));
        const inline = document.querySelectorAll('.ctl-select-panel [role="option"]').length;
        document.querySelector('.ctl-select-panel [role="option"]:nth-child(4)').click();
        const choice = { inline, open: Boolean(document.querySelector('.ctl-select-panel')), shown: border.value, json: read().json.includes('"border": "strong"') };
        return {
          choice,
          first: card === document.querySelector('.spl-detail-body .gallery-card'),
          pills: [...groups[0].querySelectorAll('.g-surface-pill')].map((pill) => pill.textContent),
          rows: rows.map(name),
          shapes: rows.map((row) => row.querySelectorAll('.g-surface-shape').length),
          knobs: groups[2].querySelectorAll('.g-surface-pill').length,
          flat: getComputedStyle(groups[0].querySelector('.g-surface-pill')).backgroundColor,
          header: getComputedStyle(rows[0].querySelector('.g-surface-header')).borderRadius,
          glass: getComputedStyle(rows.find((row) => name(row) === 'glass').querySelector('.g-surface-composer')).backdropFilter,
          before,
          after,
        };
      });
      assert.equal(surface.first, true, 'the surface styles card opens the chat controls subpage');
      assert.deepEqual(surface.pills, STYLES, 'one pill per shared recipe');
      assert.deepEqual(surface.rows, ['unconfigured', ...STYLES], 'a coded default row above one row per recipe');
      assert.deepEqual(surface.shapes, surface.rows.map(() => 3), 'each row shows the composer, header and bubble shapes');
      assert.equal(surface.knobs, 16, 'eight fill tones, three borders and five elevations');
      assert.equal(surface.flat, 'rgba(0, 0, 0, 0)', 'the flat recipe paints no fill');
      assert.equal(surface.header, '22px', 'a header control circle is half the 44px stage control size');
      assert.match(surface.glass, /blur\(8px\)/, 'the glass recipe blurs what is behind it');
      assert.equal(surface.before.controls, 8, 'the playground exposes eight levers');
      assert.deepEqual(surface.choice, { inline: 4, open: false, shown: 'strong', json: true }, 'a choice lever picks from its inline list');
      assert.equal(surface.before.playShapes, 3, 'the playground previews the three shapes');
      assert.match(surface.before.blur, /blur\(8px\)/, 'the playground starts from the glass blur');
      assert.match(surface.after.blur, /blur\(16px\)/, 'moving the blur lever repaints the preview');
      assert.match(surface.after.json, /"blur_px": 16/, 'the playground shows the config it paints');
      await back();

      // Chat action panels get theirs, drawn by the chat's own panel code.
      await page.waitForSelector('.spl-anchors .gallery-panel[data-panel="mini-transcript"]', { state: 'attached' });
      await open('chat-panels', '.gallery-panel[data-panel="mini-transcript"]');
      const panels = await page.$$eval('.spl-detail-body .gallery-panel', (nodes) => nodes.map((node) => ({
        id: node.dataset.panel,
        drawn: !!node.querySelector('.chat-action, .chat-activity-panel, .v2-activity-group, .v2-activity-body, .composer-suggestion, .message-admission-status'),
        text: node.textContent,
      })));
      assert.deepEqual(panels.map((panel) => panel.id), [
        'credential', 'credential-saved', 'access', 'access-revoke', 'access-removed', 'site',
        'tool-approval', 'messaging-approval', 'run-waiting', 'send-error',
        'review-checking', 'review-refused', 'review-refused-own', 'review-failed',
        'choice', 'choice-answered', 'form', 'form-paged', 'form-answered', 'form-dismissed', 'status', 'todo',
        'activity', 'run-activity', 'activity-group', 'activity-group-open', 'mini-transcript',
      ], `every panel variant is in the panels subpage at ${width}px`);
      for (const panel of panels) assert.ok(panel.drawn && !/needs the running chat/.test(panel.text), `${panel.id} draws`);
      await back();

      // The page where a person connects an outside agent: the whole way, asked of the samples only.
      const asked = [];
      page.on('request', (request) => { if (request.url().includes('/api/')) asked.push(request.url()); });
      await open('outside-agents', '.connect h1');
      const demo = page.locator('.gallery-panel[data-panel="connect"]');
      assert.equal(await demo.locator('.connect h1').innerText(), `Connect claude.ai to ${brand.name}`);
      if (process.env.SHOTS) { await page.waitForTimeout(400); await page.screenshot({ path: `${process.env.SHOTS}/components-${width}-${light ? 'light' : 'dark'}.png` }); }
      await demo.getByLabel('Agent', { exact: true }).fill('basil');
      await demo.getByRole('button', { name: /Basil & Ember/ }).click();
      await demo.getByRole('button', { name: 'Continue as visitor' }).click();
      await demo.getByText('You are connected as a visitor').waitFor();
      await demo.getByRole('button', { name: 'One agent’s link' }).click();
      await demo.getByLabel('Username').fill('admin');
      await demo.getByLabel('Password', { exact: true }).fill('sample');
      await demo.getByRole('button', { name: 'Sign in', exact: true }).click();
      await demo.getByText('Signed in as admin').waitFor();
      await demo.getByRole('button', { name: 'Allow' }).click();
      await demo.getByText('You are connected as admin').waitFor();
      await demo.getByRole('button', { name: 'Unverified app' }).click();
      await demo.getByText('We could not verify this app.').waitFor();
      assert.deepEqual(asked, [], 'the demonstration asks the server nothing');
      await back();

      // The list is back, and the panel specimens did not leak into it.
      assert.equal(await page.$$eval('.spl-menu .gallery-panel', (nodes) => nodes.length), 0, 'the list holds no specimens');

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
