// Browser fixture for the web/ shell: sidebar, main header, empty body, footer,
// and the phone drawer. Runs the real files from disk through a tiny static
// server so the module graph and the CSS both exercise the shipped assets.
//
// The chat is stripped on purpose: this fixture also proves it is really gone.

import test from 'node:test';
import assert from 'node:assert/strict';
import { createServer } from 'node:http';
import { readFile } from 'node:fs/promises';
import { fileURLToPath } from 'node:url';
import path from 'node:path';

const HERE = path.dirname(fileURLToPath(import.meta.url));
const WEB = path.resolve(HERE, '..');

const TYPES = {
  '.html': 'text/html; charset=utf-8',
  '.css': 'text/css; charset=utf-8',
  '.js': 'text/javascript; charset=utf-8',
  '.mjs': 'text/javascript; charset=utf-8',
  '.json': 'application/json; charset=utf-8',
  '.svg': 'image/svg+xml',
};

// Serves web/ plus the two API answers the shell asks for. `admin` decides what
// /api/v3/auth/me reports, which is what gates the Administrator group.
// `missing` lists config paths answered 404, to exercise the built-in fallbacks.
// `delays` maps a /web/ path to milliseconds its file is served late (a slow page load).
function startServer(admin, missing = [], delays = {}) {
  const server = createServer(async (request, response) => {
    const url = new URL(request.url, 'http://127.0.0.1');
    const send = (status, body, type = 'application/json; charset=utf-8') => {
      // The real route resolves a chat file for ?profile= (common, then that profile) into one flat
      // document, which is what the browser's loader (components/chat-config) reads; the fixtures
      // below are written in the files' own shape, so they are flattened here the same way.
      const profile = url.searchParams.get('profile');
      if (status === 200 && profile && url.pathname.startsWith('/config/web/chat/') && type.startsWith('application/json')) {
        const merge = (base, over) => {
          if (over === null || over === undefined) return base;
          if (Array.isArray(over) || typeof over !== 'object') return over;
          const out = { ...(base || {}) };
          for (const [key, value] of Object.entries(over)) out[key] = merge(base?.[key], value);
          return out;
        };
        const document = JSON.parse(body);
        const flat = merge(document.common || {}, document[profile] || {});
        body = JSON.stringify(flat);
      }
      response.writeHead(status, { 'content-type': type, 'cache-control': 'no-store' });
      response.end(body);
    };
    if (missing.includes(url.pathname)) return send(404, '{"error":"not found"}');

    if (url.pathname === '/api/v3/auth/me') {
      return send(200, JSON.stringify({ is_admin: admin, user_id: 'fixture', csrf_token: 'fixture' }));
    }
    // Two unread notifications and one person asking for help: 3 beside the Notifications link.
    if (url.pathname === '/api/v3/notifications/counts') {
      return send(200, JSON.stringify({
        notices: ['one', 'two'], help: 1, alerts: false,
        messages: { count: 0, newest: null }, team: null,
        announcements: { count: 0, newest: null },
      }));
    }
    if (url.pathname === '/api/v3/models/agents') {
      return send(200, JSON.stringify({ agents: [{ id: 'fixture-agent', name: 'Fixture Agent', avatar_color: '#4338CA', owned: true }] }));
    }
    // The shell reads its geometry from here; the fixture serves it so the measured
    // values come from config, not from CSS fallbacks. The default agent's mobile frame
    // differs from the app's so a per-agent card geometry is exercised (tighter corners,
    // heavier accent border).
    if (url.pathname === '/config/web/chat/chat-shell.json') {
      const shell = {
        version: 1,
        common: {
          surface: { background: 'transparent', border: 'none', radius: '0', shadow: 'none' },
          column: { width: 400, unit: 'px', min_width_px: 250, draggable: true },
          divider: { hit_width_px: 14, grip_width_px: 2, grip_height_px: 36, grip_height_active_px: 56 },
          breakpoints: { mobile_px: 800, column_clamp_px: 514 },
        },
        desktop: { chat_is: 'column', narrow_follows_mobile: false },
        mobile: {
          chat_is: 'page',
          narrow_follows_mobile: true,
          surface: { style: 'plain', radius_px: 33, border: 'line' },
        },
        widget: { chat_is: 'embed', narrow_follows_mobile: false },
      };
      if (url.searchParams.get('agent') === 'shared_default') {
        shell.mobile.surface = { ...shell.mobile.surface, radius_px: 27, border_width_px: 2, border_tone: 'accent' };
      }
      return send(200, JSON.stringify(shell));
    }
    // Chat header placement: the sidebar control in the mobile block only.
    if (url.pathname === '/config/web/chat/chat-header.json') {
      return send(200, JSON.stringify({
        version: 1,
        common: {
          rows: [
            { left: [], center: [], right: [] },
            { left: [], center: [], right: [] },
            { left: [], center: [], right: [] },
          ],
        },
        desktop: {},
        mobile: {
          controls: { default: { size_px_coarse: 40, space_px: 4, hit_px: 44 } },
          rows: [
            { left: ['sidebar'], center: [], right: [], surface: { fill: 'tint' } },
            { left: [], center: [], right: [] },
            { left: [], center: [], right: [] },
          ],
        },
        widget: {},
      }));
    }
    // Style recipes: the glass recipe the composer bar names, as config/web/styles.json.
    if (url.pathname === '/config/web/styles.json') {
      return send(200, JSON.stringify({
        styles: {
          glass: { fill_alpha: 0.5, backdrop: { blur_px: 8, saturate: 1.4 }, elevation: 2, bevel_px: 4 },
          raised: { fill: 'elev', elevation: 2, highlight: 'top' },
        },
      }));
    }
    // Bubbles: agent on the tint, user on the stronger tint, as config/web/chat/chat-messages.json.
    if (url.pathname === '/config/web/chat/chat-messages.json') {
      return send(200, JSON.stringify({
        common: {
          padding_top_px: 24,
          padding_bottom_px: 80,
          fade_top_px: 20,
          fade_bottom_px: 60,
          user: { max_width_pct: 80, surface: { style: 'raised', fill: 'tint_strong' } },
          agent: { surface: { fill: null } },
        },
        desktop: {},
        mobile: {},
      }));
    }
    // Composer placement: the four buttons in the third row, attach left, the rest right.
    if (url.pathname === '/config/web/chat/chat-footer.json') {
      return send(
        200,
        JSON.stringify({
          version: 2,
          common: {
            surface: { style: 'glass', fill: 'tint', margin_px: [0, 12, 12, 12] },
            controls: {
              default: { size_px: 34, size_px_coarse: 40, space_px: 4, hit_px: 44 },
              input: { label: 'Message', placeholder: null, rows: 1 },
            },
            commands: { fallback: 'message', entries: {} },
            active: {
              rows: {
                '1': { left: [], center: ['input'], right: [] },
                '2': { left: [], center: [], right: [] },
                '3': { left: ['attach'], center: [], right: ['stop', 'mic', 'send'] },
              },
            },
            idle: {
              rows: {
                '1': { left: [], center: [], right: [] },
                '2': { left: ['attach'], center: ['input'], right: ['stop', 'mic', 'send'] },
                '3': { left: [], center: [], right: [] },
              },
            },
          },
          desktop: {},
          mobile: {},
          widget: {},
        }),
      );
    }
    const top = url.pathname.startsWith('/web/') ? WEB : null;
    if (!top) return send(404, '{"error":"not found"}');

    const wait = delays[url.pathname];
    if (wait) await new Promise((resolve) => setTimeout(resolve, wait));
    const relative = url.pathname.replace(/^\/web\//, '') || 'index.html';
    const file = path.join(top, relative);
    if (!file.startsWith(top)) return send(403, '{"error":"forbidden"}');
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

async function withPage(admin, run, missing = [], delays = {}) {
  const { chromium } = await import(process.env.PLAYWRIGHT_MODULE || 'playwright');
  const { server, origin } = await startServer(admin, missing, delays);
  const browser = await chromium.launch({
    headless: true,
    executablePath: process.env.CHROMIUM_PATH,
    args: ['--no-sandbox'],
  });
  try {
    await run({ browser, origin });
  } finally {
    await browser.close();
    await new Promise((resolve) => server.close(resolve));
  }
}

// Reads the mounted chat shell: its three regions and its rendered size.
async function probeShell(page) {
  return page.evaluate(() => {
    const panel = document.querySelector('.chat-surface');
    if (!panel) return null;
    const header = panel.querySelector('.chat-panel-head');
    const footer = panel.querySelector('#composer');
    const inner = panel.querySelector('#chat-messages-inner');
    const box = panel.getBoundingClientRect();
    return {
      headerChildren: header ? header.children.length : -1,
      footerChildren: footer ? footer.children.length : -1,
      innerChildren: inner ? inner.children.length : -1,
      height: Math.round(box.height),
      width: Math.round(box.width),
    };
  });
}

const VIEWPORTS = [
  { name: 'desktop', width: 1280, height: 900, touch: false },
  { name: 'phone', width: 390, height: 844, touch: true },
];

for (const viewport of VIEWPORTS) {
  for (const light of [false, true]) {
    const theme = light ? 'light' : 'dark';

    test(`shell renders at ${viewport.name} in ${theme}`, async () => {
      await withPage(true, async ({ browser, origin }) => {
        const context = await browser.newContext({
          viewport: { width: viewport.width, height: viewport.height },
          hasTouch: viewport.touch,
          isMobile: viewport.touch,
        });
        const page = await context.newPage();
        const errors = [];
        page.on('pageerror', (error) => errors.push(String(error)));
        page.setDefaultTimeout(8000);

        await page.goto(`${origin}/web/index.html`, { waitUntil: 'load' });

        // The boot curtain hides the shell until its first page has drawn.

        await page.waitForFunction(() => !document.body.classList.contains('is-booting'));
        if (light) {
          await page.evaluate(() => document.body.classList.add('light-mode'));
        }

        // Sidebar renders the signed-in groups and the agent list from the API.
        await page.waitForSelector('#sidebar-nav .nav-item', { state: 'attached' });
        const groups = await page.$$eval('.nav-group-title', (nodes) => nodes.map((node) => node.textContent));
        assert.deepEqual(groups, ['Agent Management']);
        const rows = (where) => page.$$eval(`${where} .nav-item .nav-label`, (nodes) => nodes.map((node) => node.textContent));
        assert.deepEqual((await rows('#sidebar-nav')).slice(0, 2), ['Administrator', 'All Sessions']);
        assert.deepEqual(await rows('#sidebar-pins'), ['Wiki', 'Plans', 'Notifications']);
        const agentLabels = await page.$$eval('.nav-item .nav-label', (nodes) => nodes.map((node) => node.textContent));
        assert.ok(agentLabels.includes('Fixture Agent'), 'agent from /api/v3/models/agents is listed');
        assert.ok(agentLabels.includes('New Agent'), 'New agent entry is listed');
        // The sidebar's agent mark is the letter on the colour stored with that agent.
        const fixtureNav = page.locator('.nav-item').filter({ hasText: 'Fixture Agent' });
        assert.equal(await fixtureNav.locator('.nav-avatar').innerText(), 'F');
        assert.equal(await fixtureNav.locator('.nav-avatar').evaluate((el) => getComputedStyle(el).backgroundColor), 'rgb(67, 56, 202)', 'the sidebar uses the stored agent colour');

        // The shell is header, empty body and footer: three regions, nothing else.
        assert.equal(await page.locator('.content-head').count(), 1, 'one content header');
        assert.equal(await page.locator('.main-foot').count(), 0, 'no main footer');
        assert.equal(await page.locator('.content-head').isVisible(), true, 'header is visible');
        assert.equal(await page.locator('.main-foot').count(), 0, 'the shell has no footer strip');
        assert.equal(await page.locator('#page-title').textContent(), 'All Sessions', 'header names the route');
        assert.equal(await page.locator('.main-foot').count(), 0, 'no footer strip on the content region');
        assert.equal(await page.locator('.content-head-left .sidebar-button').count(), 1, 'the content header carries the sidebar button');
        assert.equal(await page.locator('.content-head-right .content-head-btn').count(), 1, 'the content header carries the chat button');

        // The body holds only the placeholder page: title plus one line.
        const bodyLines = await page.$$eval('#page-body > *', (nodes) => nodes.length);
        assert.ok(bodyLines >= 1, 'the placeholder page rendered into the body');

        // The card is the raised surface: no border, elevation instead. The start page is a
        // moved page now, so a card is added to measure the shell's own style.
        const cardStyle = await page.evaluate(() => {
          const node = document.createElement('div');
          node.className = 'card';
          document.getElementById('page-body').append(node);
          const styles = getComputedStyle(node);
          const result = { border: styles.borderTopWidth, shadow: styles.boxShadow };
          node.remove();
          return result;
        });
        assert.equal(cardStyle.border, '0px', 'the card has no border');
        assert.notEqual(cardStyle.shadow, 'none', 'the card carries elevation');

        // The old chat chrome is gone: no divider grip and no message bubbles.
        for (const selector of ['#chat-resize-handle', '.msg']) {
          assert.equal(await page.locator(selector).count(), 0, `${selector} must not exist`);
        }
        const chatVar = await page.evaluate(() =>
          getComputedStyle(document.documentElement).getPropertyValue('--chat-panel-width').trim(),
        );
        if (viewport.name === 'desktop') {
          assert.equal(chatVar, '400px', 'the column starting width comes from the shell config');
        } else {
          assert.match(chatVar, /^\d+(\.\d+)?(px|%)$/, 'the column width is a configured length');
        }

        // The shell fills the viewport with no sideways overflow at either width.
        const overflow = await page.evaluate(
          () => document.documentElement.scrollWidth - document.documentElement.clientWidth,
        );
        assert.ok(overflow <= 1, `no horizontal overflow (${overflow})`);

        if (viewport.name === 'desktop') {
          // Collapsing the sidebar leaves an icon rail (the width animates).
          await page.click('#sidebar-toggle');
          assert.equal(await page.evaluate(() => document.body.classList.contains('sidebar-collapsed')), true);
          await page.waitForFunction(() => document.querySelector('#sidebar').getBoundingClientRect().width <= 80);
          const rail = await page.$eval('#sidebar', (node) => node.getBoundingClientRect().width);
          assert.ok(rail <= 80, `collapsed sidebar is a rail (${rail}px)`);
          assert.equal(await page.locator('#sidebar .brand-name').isVisible(), false, 'labels hide in the rail');

          // The stage splits between the main panel, the divider and the chat column.
          const shared = await page.evaluate(() => {
            const width = (id) => Math.round(document.getElementById(id).getBoundingClientRect().width);
            const stage = document.querySelector('.shell-body');
            const styles = getComputedStyle(stage);
            // The stage carries the shell gap, so compare against its content width.
            return {
              stage: Math.round(
                stage.getBoundingClientRect().width -
                  parseFloat(styles.paddingLeft) -
                  parseFloat(styles.paddingRight),
              ),
              main: width('content'),
              column: width('chat-panel'),
              divider: width('chat-divider'),
            };
          });
          assert.ok(shared.main > 500, `main panel keeps the larger share (${shared.main}px)`);
          assert.ok(
            Math.abs(shared.main + shared.divider + shared.column - shared.stage) <= 2,
            `main, divider and column fill the stage (${JSON.stringify(shared)})`,
          );

          // Both header controls must render at button size: a squeezed header once
          // collapsed these slots to zero width and the buttons became invisible.
          // Desktop: the sidebar has its own collapse button, so the header carries no sidebar button
          // and the bell starts at the page's edge, the title beside it. The chat button shows here too, where it hides
          // and shows the chat column.
          assert.equal(await page.locator('#sidebar-button').isVisible(), false, 'no sidebar button in the desktop header');
          assert.equal(await page.locator('#sidebar-toggle').isVisible(), true, 'the sidebar keeps its own button');
          assert.equal(await page.locator('#bell-button').isVisible(), true, 'the bell shows');
          assert.equal(await page.evaluate(() => Math.round(document.querySelector('#bell-button').getBoundingClientRect().left
            - document.querySelector('.content-head').getBoundingClientRect().left)), 24, 'the bell starts at the page edge');
          assert.equal(
            await page.locator('.content-head-right #chat-button').isVisible(),
            true,
            'the desktop content header carries the chat button',
          );
          await page.waitForSelector('#chat-panel .chat-surface');
          await page.click('#chat-button');
          assert.equal(await page.locator('#chat-panel').isVisible(), false, 'the chat button hides the column');
          await page.click('#chat-button');
          assert.equal(await page.locator('#chat-panel').isVisible(), true, 'the chat button shows the column again');

          // The chat is a column beside the main panel, always visible and edgeless.
          await page.waitForSelector('#chat-panel .chat-surface');
          const geometry = await page.evaluate(() => {
            const col = document.getElementById('chat-panel');
            const divider = document.getElementById('chat-divider');
            const panel = document.getElementById('chat-panel');
            const styles = getComputedStyle(panel);
            return {
              columnWidth: Math.round(col.getBoundingClientRect().width),
              dividerWidth: Math.round(divider.getBoundingClientRect().width),
              border: styles.borderTopWidth,
              radius: styles.borderTopLeftRadius,
              shadow: styles.boxShadow,
            };
          });
          assert.ok(geometry.columnWidth > 200, `chat column is visible (${geometry.columnWidth}px)`);
          assert.equal(geometry.dividerWidth, 14, 'the divider is the configured 14px hit area');
          assert.equal(geometry.border, '0px', 'the panel has no border');
          assert.equal(geometry.radius, '0px', 'the panel has no radius');
          assert.equal(geometry.shadow, 'none', 'the panel has no shadow');

          const shell = await probeShell(page);
          assert.ok(shell, 'chat panel is mounted in the column');
          // The mount records what it was filled for, so another agent can replace it later.
          const mountId = await page.evaluate(
            () => document.getElementById('chat-panel').dataset.chatMount || '',
          );
          assert.ok(mountId.startsWith('desktop|'), `the panel records its mount identity (${mountId})`);
          assert.ok(shell.headerChildren >= 1, 'the chat header grid is mounted');
          assert.ok(shell.footerChildren >= 1, 'the composer grid fills the footer region');
          // The fixture serves no sessions, so the chat attaches to none (no Main Chat fallback) and
          // draws the empty new-chat transcript.
          await page.waitForSelector('#chat-panel #chat-messages:not([data-transcript="empty"])');
          assert.ok(shell.height > 300, `chat panel fills the height (${shell.height}px)`);

          // Dragging the divider left widens the column and clamps at the config floor.
          const before = geometry.columnWidth;
          const handle = await page.locator('#chat-divider').boundingBox();
          await page.mouse.move(handle.x + handle.width / 2, handle.y + handle.height / 2);
          await page.mouse.down();
          await page.mouse.move(handle.x + handle.width / 2 - 80, handle.y + handle.height / 2, { steps: 8 });
          await page.mouse.up();
          const after = await page.$eval('#chat-panel', (node) => Math.round(node.getBoundingClientRect().width));
          assert.ok(after > before + 40, `dragging left widened the chat column (${before} -> ${after})`);
          assert.equal(await page.evaluate(() => document.body.classList.contains('chat-resizing')), false);

          // An untouched composer rests idle: one row, the field beside its buttons.
          const restState = await page.evaluate(() => ({
            state: document.querySelector('#composer')?.dataset.composerState,
            rows: getComputedStyle(document.querySelector('#composer .composer-grid')).gridTemplateRows.split(' ').length,
            // The field and the attach button share one line.
            sameLine: (() => {
              const input = document.querySelector('#composer .composer-input').getBoundingClientRect();
              const attach = document.querySelector('#composer .composer-btn-attach').getBoundingClientRect();
              return attach.top < input.bottom && input.top < attach.bottom;
            })(),
          }));
          assert.equal(restState.state, 'idle', 'the composer mounts idle');
          assert.equal(restState.rows, 1, 'idle shows one row');
          assert.equal(restState.sameLine, true, 'idle keeps the field beside its buttons');

          // Focusing the field promotes it to active, and focus survives the rebuild.
          await page.click('#composer .composer-input');
          await page.waitForFunction(
            () => document.querySelector('#composer')?.dataset.composerState === 'primary',
          );
          assert.equal(
            await page.evaluate(() => document.activeElement?.id),
            'chat-input',
            'focus survives the idle to active switch',
          );

          // Stop shows only while the session is live (.session-live); mark it live to lay it out.
          assert.equal(
            await page.$eval('.composer-btn-stop', (b) => getComputedStyle(b).display),
            'none',
            'stop is hidden while the session is idle',
          );
          await page.evaluate(() => document.body.classList.add('session-live'));
          // The composer dock is a 3x3 grid: empty rows collapse, row 3 holds the buttons.
          const composer = await page.evaluate(() => {
            const grid = document.querySelector('#composer .composer-grid');
            const rows = grid ? getComputedStyle(grid).gridTemplateRows.split(' ') : [];
            // The shown buttons from left to right, named by label (the mode pill by its text).
            const shown = [...document.querySelectorAll('#composer .composer-btn')]
              .filter((b) => !b.hidden)
              .sort((a, b) => a.getBoundingClientRect().left - b.getBoundingClientRect().left)
              .map((b) => b.getAttribute('aria-label') || b.textContent.trim());
            return {
              hasGrid: Boolean(grid),
              rowCount: rows.length,
              first: shown[0],
              last: shown.slice(-3),
              stop: Boolean(document.querySelector('.composer-btn-stop')),
              send: Boolean(document.querySelector('.composer-btn-send')),
              mic: Boolean(document.querySelector('.composer-btn-mic svg rect')),
              square: Boolean(document.querySelector('.composer-btn-stop svg rect')),
              triangle: Boolean(document.querySelector('.composer-btn-send svg path')),
              field: Boolean(document.querySelector('#composer .composer-input')),
              fieldWide: (() => {
                const element = document.querySelector('#composer .composer-input');
                const input = element?.getBoundingClientRect();
                const box = grid?.getBoundingClientRect();
                // The field's margin box spans the row: its control space is part of the row it holds.
                const style = element && getComputedStyle(element);
                const margins = style ? parseFloat(style.marginLeft) + parseFloat(style.marginRight) : 0;
                return Boolean(input && box && input.width + margins >= box.width - 1);
              })(),
              fieldValue: document.querySelector('#composer .composer-input')?.value ?? null,
              fieldClear: (() => {
                const input = document.querySelector('#composer .composer-input');
                const attach = document.querySelector('#composer .composer-btn-attach');
                if (!input || !attach) return { clear: false, missing: input ? 'attach' : 'input' };
                const i = input.getBoundingClientRect();
                const a = attach.getBoundingClientRect();
                return {
                  clear: i.bottom <= a.top + 1,
                  field: [Math.round(i.top), Math.round(i.bottom)],
                  attach: [Math.round(a.top), Math.round(a.bottom)],
                  fieldHeight: Math.round(i.height),
                  rows: getComputedStyle(document.querySelector('#composer .composer-grid')).gridTemplateRows,
                };
              })(),
            };
          });
          assert.equal(composer.hasGrid, true, 'the composer grid is mounted');
          assert.equal(composer.rowCount, 2, 'the active composer shows the field row and the buttons row');
          assert.equal(composer.field, true, 'the text field is mounted');
          assert.equal(composer.fieldWide, true, 'the active composer gives the field the whole first row');
          assert.equal(composer.fieldValue, '', 'the field starts empty');
          assert.equal(
            composer.fieldClear.clear,
            true,
            `the field sits clear of the buttons instead of overlapping them (${JSON.stringify(composer.fieldClear)})`,
          );
          assert.equal(composer.first, 'Attach files', 'attach sits at the left');
          assert.deepEqual(
            composer.last,
            ['Stop', 'Dictate', 'Send'],
            'stop, mic and send sit at the right',
          );
          assert.equal(composer.stop, true, 'stop uses the stop variant');
          assert.equal(composer.send, true, 'send uses the send variant');
          assert.equal(composer.square, true, 'stop draws the square icon');
          assert.equal(composer.triangle, true, 'send draws the triangle icon');
          assert.equal(composer.mic, true, 'mic draws the microphone icon');

          // The bar itself: panel surface, as tall as its largest control, pill radius.
          const bar = await page.evaluate(() => {
            const el = document.querySelector('#composer .composer-surface');
            if (!el) return null;
            const styles = getComputedStyle(el);
            // A control's height counts the space around it (control-box.css).
            const heights = [...el.querySelectorAll('.composer-btn')].map((b) => {
              const style = getComputedStyle(b);
              return b.getBoundingClientRect().height + parseFloat(style.marginTop) + parseFloat(style.marginBottom);
            });
            const right = [...el.querySelectorAll('.composer-btn-stop, .composer-btn-mic, .composer-btn-send')].map((b) => b.getBoundingClientRect());
            const host = el.parentElement.getBoundingClientRect();
            const box = el.getBoundingClientRect();
            return {
              height: el.getBoundingClientRect().height,
              tallest: Math.max(...heights, 0),
              radius: parseFloat(styles.borderTopLeftRadius),
              background: styles.backgroundColor,
              fillVar: el.style.getPropertyValue('--surface-fill'),
              surfaceName: el.dataset.surface,
              hasRule: Boolean(document.getElementById('surface-styles')),
              ruleLength: document.getElementById('surface-styles')?.textContent?.length ?? 0,
              border: styles.borderTopWidth,
              backdrop: styles.backdropFilter,
              shadow: styles.boxShadow,
              padding: styles.paddingTop,
              grid: el.querySelector('.composer-grid')?.getBoundingClientRect().height ?? 0,
              size: right[0]?.width ?? 0,
              space: getComputedStyle(el.querySelector('.composer-btn')).marginTop,
              gaps: right.slice(1).map((r, i) => r.left - right[i].right),
              hit: parseFloat(getComputedStyle(el.querySelector('.composer-btn'), '::after').width),
              edges: [box.left - host.left, host.right - box.right, host.bottom - box.bottom],
            };
          });
          assert.ok(bar, 'the composer bar is mounted');
          assert.ok(
            Math.abs(bar.height - bar.grid) <= 1,
            `the bar covers its whole grid (${bar.height} vs ${bar.grid})`,
          );
          assert.ok(
            bar.height + 1 >= bar.tallest,
            `the bar is never shorter than its largest control (${bar.height} vs ${bar.tallest})`,
          );
          assert.ok(
            Math.abs(bar.radius - bar.tallest / 2) <= 1,
            `the radius follows one row of controls, not the bar height (${bar.radius} vs ${bar.tallest / 2})`,
          );
          // chat-footer.json fills the bar with the tint, one step off the page background.
          assert.ok(bar.fillVar.includes('var(--bg-tint)'), `the bar takes the configured tint ${JSON.stringify(bar)}`);
          assert.notEqual(
            bar.background,
            await page.evaluate(() => getComputedStyle(document.body).backgroundColor),
            `the tinted bar stands apart from the page background ${JSON.stringify(bar)}`,
          );
          // The fixture's glass bar takes the new coded floating defaults underneath it: a half
          // see-through tint, 10px frost and a top highlight.
          assert.equal(bar.surfaceName, 'glass', `the bar keeps the configured glass recipe ${JSON.stringify(bar)}`);
          assert.match(bar.background, /\/ 0\.5\)$/, `the fill is half see-through ${JSON.stringify(bar)}`);
          assert.equal(bar.backdrop, 'blur(10px) saturate(1)', `the surface frosts what is behind ${JSON.stringify(bar)}`);
          assert.ok((bar.shadow.match(/inset/g) || []).length >= 1, `the surface carries a highlight ${JSON.stringify(bar)}`);
          assert.equal(bar.border, '0px', 'the edge is a highlight, not a border that changes the size');
          // controls.default: 34px circles with 4px of bar colour around each, so neighbours sit
          // 8px apart, a row is 42px tall, and the 44px hit_px reaches past the 42px box.
          assert.equal(bar.size, 34, `buttons take size_px ${JSON.stringify(bar)}`);
          assert.equal(bar.space, '4px', `buttons take space_px ${JSON.stringify(bar)}`);
          for (const gap of bar.gaps) assert.ok(Math.abs(gap - 8) <= 0.5, `neighbours sit two spaces apart ${JSON.stringify(bar)}`);
          assert.ok(Math.abs(bar.tallest - 42) <= 0.5, `a row is a control plus its space ${JSON.stringify(bar)}`);
          assert.equal(bar.hit, 44, `the touch target reaches hit_px ${JSON.stringify(bar)}`);
          assert.deepEqual(bar.edges.map(Math.round), [12, 12, 12], `margin_px keeps the bar off the panel edges ${JSON.stringify(bar)}`);
          assert.equal(bar.padding, '0px', 'the bar takes no padding unless the config sets it');

          // The chat header is its own region; desktop gets no mobile-only controls.
          const headControls = await page.evaluate(
            () => document.querySelectorAll('.chat-panel-head .sidebar-button').length,
          );
          assert.equal(headControls, 0, 'the desktop chat header carries no sidebar control');

          // The main content and sidebar sit in from their edges; the chat column does not move.
          // All sessions is a full-bleed page (meta.fullBleed), so the shell's body padding is
          // read with that page setting lifted, then put back.
          assert.equal(await page.evaluate(() => document.body.classList.contains('page-full-bleed')), true, 'All sessions runs edge to edge');
          assert.equal(await page.evaluate(() => getComputedStyle(document.querySelector('.content-body')).paddingLeft), '0px', 'a full-bleed page drops the body padding');
          const spacing = await page.evaluate(() => ({
            body: (() => {
              document.body.classList.remove('page-full-bleed');
              const value = getComputedStyle(document.querySelector('.content-body')).paddingLeft;
              document.body.classList.add('page-full-bleed');
              return value;
            })(),
            head: getComputedStyle(document.querySelector('.content-head')).paddingLeft,
            sidebar: getComputedStyle(document.querySelector('.sidebar-scroll')).paddingLeft,
            row: getComputedStyle(document.querySelector('.nav-item')).paddingLeft,
            chat: getComputedStyle(document.getElementById('chat-panel')).paddingLeft,
          }));
          assert.deepEqual(spacing, { body: '24px', head: '24px', sidebar: '12px', row: '10px', chat: '0px' }, 'page and sidebar spacing');
        } else {
          // Phone: the sidebar is a drawer over the stage.
          assert.equal(await page.locator('#sidebar-button').isVisible(), true, 'sidebar button shows at phone width');
          // A squeezed header once collapsed the slot to zero width and the button became invisible.
          const sidebarBox = await page.locator('#sidebar-button').boundingBox();
          assert.ok(sidebarBox.width >= 30 && sidebarBox.height >= 30, `the sidebar button renders at button size ${JSON.stringify(sidebarBox)}`);
          // Watch the shared shelf's transitions: the drawer and the backdrop must move, even
          // though opening moves them into the content card first.
          await page.evaluate(() => {
            window.__sidebarRuns = [];
            document.getElementById('sidebar').addEventListener('transitionrun', (event) => window.__sidebarRuns.push('sidebar:' + event.propertyName));
            document.getElementById('sidebar-backdrop').addEventListener('transitionrun', (event) => window.__sidebarRuns.push('backdrop:' + event.propertyName));
          });
          await page.click('#sidebar-button');
          assert.equal(await page.evaluate(() => document.body.classList.contains('menu-open')), true);
          await page.waitForFunction(() => window.__sidebarRuns.includes('sidebar:transform') && window.__sidebarRuns.includes('backdrop:opacity'));
          // The drawer slides in, so wait for the transform to settle before measuring.
          await page.waitForFunction(() => document.querySelector('#sidebar').getBoundingClientRect().x >= 0);
          await page.waitForFunction(() => getComputedStyle(document.querySelector('#sidebar')).transform === 'none');
          const drawer = await page.$eval('#sidebar', (node) => node.getBoundingClientRect().x);
          assert.ok(drawer >= 0, `drawer slides into view (x=${drawer})`);
          // The drawer moves inside the content panel and is clipped by its 25 px corners; it
          // writes no radius or inset of its own.
          const contentDrawer = await page.evaluate(() => {
            const sidebar = document.getElementById('sidebar');
            const backdrop = document.getElementById('sidebar-backdrop');
            const content = document.getElementById('content');
            const panel = getComputedStyle(content);
            const drawerStyle = getComputedStyle(sidebar);
            return {
              sidebarParent: sidebar.parentElement?.id,
              backdropParent: backdrop.parentElement?.id,
              sidebarContained: sidebar.classList.contains('is-contained'),
              backdropContained: backdrop.classList.contains('is-contained'),
              panelRadius: panel.borderTopLeftRadius,
              panelOverflow: panel.overflow,
              panelPosition: panel.position,
              sidebarPosition: drawerStyle.position,
              sidebarRadius: drawerStyle.borderTopLeftRadius,
              sidebarInlineRadius: sidebar.style.borderTopLeftRadius,
              sidebarShelf: sidebar.classList.contains('shelf'),
              sidebarSide: sidebar.dataset.shelfSide,
              sidebarTransition: drawerStyle.transitionDuration,
              backdropPosition: getComputedStyle(backdrop).position,
              backdropShelf: backdrop.classList.contains('shelf-backdrop'),
              backdropTransition: getComputedStyle(backdrop).transitionDuration,
            };
          });
          assert.deepEqual(contentDrawer, {
            sidebarParent: 'content',
            backdropParent: 'content',
            sidebarContained: true,
            backdropContained: true,
            panelRadius: '25px',
            panelOverflow: 'clip',
            panelPosition: 'relative',
            sidebarPosition: 'absolute',
            sidebarRadius: '0px',
            sidebarInlineRadius: '',
            sidebarShelf: true,
            sidebarSide: 'left',
            sidebarTransition: '0.25s',
            backdropPosition: 'absolute',
            backdropShelf: true,
            backdropTransition: '0.25s',
          }, 'the content panel contains and clips its drawer');
          // Click the backdrop to the right of the open drawer, not through the sidebar, and
          // watch the drawer slide back out while the backdrop fades.
          await page.evaluate(() => { window.__sidebarRuns = []; });
          await page.click('#sidebar-backdrop', { position: { x: viewport.width - 20, y: 300 } });
          assert.equal(await page.evaluate(() => document.body.classList.contains('menu-open')), false);
          await page.waitForFunction(() => window.__sidebarRuns.includes('sidebar:transform') && window.__sidebarRuns.includes('backdrop:opacity'));
          // The closed drawer returns to its own place once the slide-out finishes, without the
          // shared shelf classes.
          await page.waitForFunction(() => {
            const sidebar = document.getElementById('sidebar');
            const backdrop = document.getElementById('sidebar-backdrop');
            return sidebar.parentElement?.classList.contains('app')
              && !sidebar.classList.contains('shelf')
              && !sidebar.classList.contains('is-contained')
              && !sidebar.hasAttribute('data-shelf-side')
              && backdrop.parentElement === document.body
              && !backdrop.classList.contains('shelf-backdrop')
              && !backdrop.classList.contains('is-contained');
          });
          assert.equal(await page.evaluate(() => document.getElementById('sidebar').nextElementSibling?.classList.contains('shell-body')), true, 'the sidebar returns before the shell stage');

          // The header's chat icon switches to the chat page and back to the panel.
          assert.equal(await page.locator('#chat-button').isVisible(), true, 'chat button shows on a phone');
          await page.click('#chat-button');
          await page.waitForFunction(() => window.location.hash === '#/chat');
          await page.waitForSelector('#chat-view .chat-surface');
          await page.waitForFunction(() => document.getElementById('page-title').textContent === 'Chat');
          assert.equal(await page.locator('#page-title').textContent(), 'Chat', 'header switches to the chat');
          assert.equal(await page.locator('#chat-button').getAttribute('aria-pressed'), 'true');
          assert.equal(await page.locator('#chat-button').getAttribute('aria-label'), 'Back to the panel');

          // The column and divider stand down on a phone; the chat is its own page.
          assert.equal(await page.locator('#chat-panel').isVisible(), false, 'no chat panel on a phone');
          assert.equal(await page.locator('#chat-divider').isVisible(), false, 'no divider on a phone');

          // The phone chat is the same empty shell, filling the body.
          const phoneShell = await probeShell(page);
          assert.ok(phoneShell, 'chat panel is mounted on a phone');
          assert.ok(phoneShell.headerChildren >= 1, 'the chat header grid is mounted on a phone');
          assert.ok(phoneShell.footerChildren >= 1, 'the composer grid fills the footer region on a phone');
          // The hidden desktop dock mounts its own copy of the shell, so scope the bubbles to the page.
          // No sessions: the phone transcript is drawn as an empty new chat, not a Main Chat.
          await page.waitForSelector('#chat-view .chat-surface #chat-messages:not([data-transcript="empty"])');
          assert.ok(phoneShell.height > 300, `chat panel fills the height (${phoneShell.height}px)`);

          // The mobile chat header carries the sidebar control from chat-header.json.
          // Scope to the page: the hidden desktop dock mounts its own copy of the shell.
          const phoneHeadControls = await page.evaluate(
            () => document.querySelectorAll('#chat-view .chat-panel-head .sidebar-button').length,
          );
          assert.equal(phoneHeadControls, 1, 'the mobile chat header carries the sidebar control');
          // With no surface block the control uses the coded floating tinted default.
          await page.waitForTimeout(400);
          const headButton = await page.$eval('#chat-view .chat-panel-head .sidebar-button', (node) => {
            const style = getComputedStyle(node);
            return {
              fill: style.backgroundColor,
              page: getComputedStyle(document.body).backgroundColor,
              radius: parseFloat(style.borderTopLeftRadius),
              half: node.getBoundingClientRect().width / 2,
            };
          });
          assert.notEqual(headButton.fill, headButton.page, `header control uses the tinted default ${JSON.stringify(headButton)}`);
          assert.ok(Math.abs(headButton.radius - headButton.half) <= 0.5, `header control is a circle ${JSON.stringify(headButton)}`);
          // The header shares the control box, and its row surface paints a tinted pill behind it.
          const headRow = await page.$eval('#chat-view .chat-head-row', (row) => {
            const style = getComputedStyle(row);
            const button = row.querySelector('[data-chat-control]');
            return {
              painted: row.style.getPropertyValue('--surface-fill'),
              radius: parseFloat(style.borderTopLeftRadius),
              height: row.getBoundingClientRect().height,
              size: button.getBoundingClientRect().width,
              space: getComputedStyle(button).marginTop,
              hit: parseFloat(getComputedStyle(button, '::after').width),
            };
          });
          assert.equal(headRow.painted, 'var(--bg-tint)', `the row surface paints the row ${JSON.stringify(headRow)}`);
          assert.ok(headRow.radius >= headRow.height / 2, `the painted row is a pill ${JSON.stringify(headRow)}`);
          assert.equal(headRow.size, 40, `header controls take size_px_coarse ${JSON.stringify(headRow)}`);
          assert.equal(headRow.space, '4px', `header controls take space_px ${JSON.stringify(headRow)}`);
          assert.ok(headRow.hit >= 44, `header touch target reaches hit_px ${JSON.stringify(headRow)}`);

          // The chat's sidebar drawer opens inside the shown agent's card: its 27 px corners,
          // 2 px accent border and clip frame the drawer, following the agent's config.
          await page.evaluate(() => { window.__sidebarRuns = []; });
          await page.click('#chat-view .chat-panel-head .sidebar-button');
          assert.equal(await page.evaluate(() => document.body.classList.contains('menu-open')), true);
          await page.waitForFunction(() => window.__sidebarRuns.includes('sidebar:transform') && window.__sidebarRuns.includes('backdrop:opacity'));
          await page.waitForFunction(() => document.querySelector('#sidebar').getBoundingClientRect().x >= 0);
          await page.waitForFunction(() => getComputedStyle(document.querySelector('#sidebar')).transform === 'none');
          const chatDrawer = await page.evaluate(() => {
            const sidebar = document.getElementById('sidebar');
            const backdrop = document.getElementById('sidebar-backdrop');
            const card = document.querySelector('#chat-view .chat-surface');
            const cardStyle = getComputedStyle(card);
            const drawerStyle = getComputedStyle(sidebar);
            return {
              sidebarInCard: sidebar.parentElement === card,
              backdropInCard: backdrop.parentElement === card,
              sidebarContained: sidebar.classList.contains('is-contained'),
              backdropContained: backdrop.classList.contains('is-contained'),
              cardRadius: cardStyle.borderTopLeftRadius,
              cardBorderWidth: cardStyle.borderTopWidth,
              cardBorderStyle: cardStyle.borderTopStyle,
              cardOverflow: cardStyle.overflow,
              sidebarPosition: drawerStyle.position,
              sidebarRadius: drawerStyle.borderTopLeftRadius,
              sidebarInlineRadius: sidebar.style.borderTopLeftRadius,
              sidebarShelf: sidebar.classList.contains('shelf'),
              sidebarSide: sidebar.dataset.shelfSide,
              sidebarWidth: sidebar.getBoundingClientRect().width,
              cardWidth: card.getBoundingClientRect().width,
            };
          });
          assert.equal(chatDrawer.sidebarInCard, true, 'the chat drawer is contained by the chat card');
          assert.equal(chatDrawer.backdropInCard, true, 'the chat backdrop is contained by the chat card');
          assert.equal(chatDrawer.sidebarContained, true);
          assert.equal(chatDrawer.backdropContained, true);
          assert.equal(chatDrawer.cardRadius, '27px', 'the card takes the default agent mobile frame radius');
          assert.equal(chatDrawer.cardBorderWidth, '2px', 'the card takes the agent border width');
          assert.equal(chatDrawer.cardBorderStyle, 'solid');
          assert.equal(chatDrawer.cardOverflow, 'clip');
          assert.equal(chatDrawer.sidebarPosition, 'absolute');
          assert.equal(chatDrawer.sidebarRadius, '0px');
          assert.equal(chatDrawer.sidebarInlineRadius, '');
          assert.equal(chatDrawer.sidebarShelf, true, 'the chat drawer is the shared shelf');
          assert.equal(chatDrawer.sidebarSide, 'left');
          assert.ok(chatDrawer.sidebarWidth <= chatDrawer.cardWidth, `the drawer stays inside the card ${JSON.stringify(chatDrawer)}`);
          // The content header is hidden on the chat route, so the way back is the
          // sidebar: open it from the chat header and pick the sessions entry.
          await page.click('#sidebar-nav [data-href="#/sessions"]');
          await page.waitForFunction(() => window.location.hash === '#/sessions');
          // The route renders asynchronously, so wait for the header to catch up.
          await page.waitForFunction(() => document.getElementById('page-title').textContent === 'All Sessions');
          assert.equal(await page.locator('#page-title').textContent(), 'All Sessions', 'and back to the panel');
          assert.equal(await page.locator('#chat-button').getAttribute('aria-pressed'), 'false');
          await page.waitForFunction(() => document.getElementById('sidebar').parentElement?.classList.contains('app') && !document.getElementById('sidebar').classList.contains('shelf') && !document.getElementById('sidebar').classList.contains('is-contained'));
        }

        assert.deepEqual(errors, [], `no page errors: ${errors.join(' | ')}`);
        await context.close();
      });
    });
  }
}

test('signed-out visitors get no Administrator group and no admin page', async () => {
  await withPage(false, async ({ browser, origin }) => {
    const page = await browser.newPage();
    const errors = [];
    page.on('pageerror', (error) => errors.push(String(error)));
    page.setDefaultTimeout(8000);
    await page.goto(`${origin}/web/index.html#/admin/dashboard`, { waitUntil: 'load' });
    // The boot curtain hides the shell until its first page has drawn.
    await page.waitForFunction(() => !document.body.classList.contains('is-booting'));
    await page.waitForSelector('#sidebar-nav .nav-item', { state: 'attached' });

    assert.equal(await page.locator('#sidebar-nav [data-admin-row]').count(), 0, 'the Administrator row is hidden when not an admin');

    await page.waitForFunction(() => document.getElementById('page-body')?.textContent?.trim().length > 0);
    const body = await page.$eval('#page-body', (node) => node.textContent);
    assert.match(body, /Administrator only/, 'the admin route refuses without the flag');
    assert.equal(await page.locator('.main-foot').count(), 0, 'no footer strip signed out either');
    assert.equal(await page.locator('.content-head-left .sidebar-button').count(), 1, 'the header still carries the sidebar button');
    assert.deepEqual(errors, []);
    await page.close();
  });
});

test('the Notifications link shows what waits, also after the sidebar is drawn again', async () => {
  await withPage(true, async ({ browser, origin }) => {
    const page = await browser.newPage();
    page.setDefaultTimeout(8000);
    await page.goto(`${origin}/web/index.html`, { waitUntil: 'load' });
    const link = '#sidebar-pins .nav-item[data-href="#/notifications"]';
    await page.waitForSelector(`${link} .nav-unread`, { state: 'attached' });
    assert.equal(await page.textContent(`${link} .nav-unread`), '3');

    // No new answer from here on: the drawn-again link has to carry the known number.
    await page.route('**/api/v3/notifications/counts', (route) => route.abort());
    await page.$eval(link, (node) => { node.dataset.before = 'yes'; });
    await page.evaluate(() => window.dispatchEvent(new Event('v3-guest-signed-in')));
    await page.waitForSelector(`${link}:not([data-before])`, { state: 'attached' });
    assert.equal(await page.textContent(`${link} .nav-unread`), '3');
    assert.equal(await page.locator(`${link} .nav-unread`).count(), 1);
    await page.close();
  });
});

test('a signed-out visitor is never counted for', async () => {
  await withPage(false, async ({ browser, origin }) => {
    const page = await browser.newPage();
    page.setDefaultTimeout(8000);
    let asked = 0;
    page.on('request', (request) => { if (request.url().endsWith('/notifications/counts')) asked += 1; });
    await page.addInitScript(() => { window.__webagentSignedOut = { agent: 'fixture-agent' }; });
    await page.goto(`${origin}/web/index.html`, { waitUntil: 'load' });
    await page.waitForFunction(() => !document.body.classList.contains('is-booting'));
    await page.waitForSelector('#sidebar-pins .nav-item[data-href="#/notifications"]', { state: 'attached' });
    assert.equal(asked, 0);
    assert.equal(await page.locator('.nav-unread').count(), 0);
    await page.close();
  });
});

test('Components opens the gallery inside the panel', async () => {
  await withPage(true, async ({ browser, origin }) => {
    // A click that leaves the app drops the whole shell, so the marker below would vanish.
    for (const [width, touch] of [[1280, false], [390, true]]) {
      for (const light of [false, true]) {
        const context = await browser.newContext({
          viewport: { width, height: touch ? 844 : 900 },
          hasTouch: touch,
          isMobile: touch,
        });
        const page = await context.newPage();
        const errors = [];
        page.on('pageerror', (error) => errors.push(String(error)));
        page.setDefaultTimeout(8000);
        await page.goto(`${origin}/web/index.html`, { waitUntil: 'load' });
        await page.waitForFunction(() => !document.body.classList.contains('is-booting'));
        await page.waitForSelector('#sidebar-nav .nav-item', { state: 'attached' });
        if (light) await page.evaluate(() => document.body.classList.add('light-mode'));

        const hrefs = await page.$$eval('#sidebar-nav .nav-item', (nodes) => nodes.map((node) => node.dataset.href));
        assert.deepEqual(hrefs.filter((href) => !href.startsWith('#')), [], `every sidebar item is an in-app route (${width}px, ${light ? 'light' : 'dark'})`);

        if (touch) {
          await page.click('#sidebar-button');
          await page.waitForFunction(() => document.querySelector('#sidebar').getBoundingClientRect().x >= 0);
        }
        await page.evaluate(() => {
          window.__fixtureDocument = 'kept';
        });
        // The row opens the first administrator page and swaps the list, in the drawer of a phone too.
        await page.click('#sidebar-nav [data-admin-row]');
        await page.waitForFunction(() => location.hash === '#/admin/dashboard');
        assert.equal(await page.locator('#sidebar-nav .nav-agent-back .nav-label').textContent(), 'Administrator');
        await page
          .locator('#sidebar-nav .nav-item', { has: page.locator('.nav-label', { hasText: /^Components$/ }) })
          .click();
        await page.waitForSelector('#page-body .gallery-card', { state: 'attached' });

        assert.ok(
          page.url().startsWith(`${origin}/web/index.html#/admin/components`),
          `the click stayed in the app (${page.url()})`,
        );
        assert.equal(await page.evaluate(() => window.__fixtureDocument), 'kept', 'the shell kept running');
        assert.equal(await page.locator('#page-title').textContent(), 'Components', 'the header names the page');
        assert.equal(
          await page.locator('#sidebar-nav .nav-item[aria-current="page"] .nav-label').textContent(),
          'Components',
          'the item marks itself as the current page',
        );
        const cards = await page.locator('#page-body .gallery-card').count();
        assert.ok(cards >= 5, `the gallery drew its cards in the panel (${cards})`);
        assert.equal(
          await page.evaluate(() => document.documentElement.scrollWidth - document.documentElement.clientWidth),
          0,
          'no sideways overflow',
        );
        if (touch) {
          assert.equal(await page.evaluate(() => document.body.classList.contains('menu-open')), false, 'the drawer closed on the way');
          // A chat drawn as an example on this page is no place for the app's own sidebar.
          await page.evaluate(() => {
            const example = Object.assign(document.createElement('div'), { innerHTML: '<div class="chat-surface" style="height:200px">Example</div>' });
            example.dataset.chatPreview = '1';
            document.querySelector('#page-body').prepend(example);
          });
          await page.click('#sidebar-button');
          await page.waitForFunction(() => document.querySelector('#sidebar').getBoundingClientRect().x >= 0);
          assert.equal(await page.evaluate(() => Boolean(document.querySelector('#sidebar').closest('.chat-surface'))), false, 'the sidebar opens in the app, not inside an example');
        }
        assert.deepEqual(errors, [], `no page errors: ${errors.join(' | ')}`);
        await context.close();
      }
    }
  });
});

test('#/automations names its page in the header (#433)', async () => {
  await withPage(true, async ({ browser, origin }) => {
    for (const [width, touch] of [[1280, false], [390, true]]) {
      const context = await browser.newContext({ viewport: { width, height: touch ? 844 : 900 }, hasTouch: touch, isMobile: touch });
      const page = await context.newPage();
      const errors = [];
      page.on('pageerror', (error) => errors.push(String(error)));
      page.setDefaultTimeout(8000);
      // The module page exports no meta, like the real one.
      await page.route('**/api/v3/modules/automation/assets/page.js*', (route) => route.fulfill({
        contentType: 'text/javascript', body: "export async function start(mount) { mount.textContent = 'automation page'; }",
      }));
      await page.route('**/api/v3/modules/automation/assets/page.css*', (route) => route.fulfill({ contentType: 'text/css', body: '' }));
      await page.goto(`${origin}/web/index.html#/automations`, { waitUntil: 'load' });
      await page.waitForFunction(() => document.getElementById('page-body')?.textContent.includes('automation page'));
      assert.equal(await page.locator('#page-title').textContent(), 'Automations', `header at ${width}px`);
      assert.deepEqual(errors, []);
      await context.close();
    }
  });
});

test('a pull refreshes, and a longer pull runs the hard refresh', async () => {
  await withPage(true, async ({ browser, origin }) => {
    const context = await browser.newContext({
      viewport: { width: 390, height: 844 },
      hasTouch: true,
      isMobile: true,
    });
    const page = await context.newPage();
    const errors = [];
    page.on('pageerror', (error) => errors.push(String(error)));
    page.setDefaultTimeout(8000);

    // Pulls from the top band by a share of the viewport height and reports the hint.
    const pull = (share) =>
      page.evaluate((fraction) => {
        const start = new Touch({ identifier: 1, target: document.body, clientX: 180, clientY: 10 });
        document.dispatchEvent(new TouchEvent('touchstart', { touches: [start], bubbles: true }));
        const moved = new Touch({
          identifier: 1,
          target: document.body,
          clientX: 180,
          clientY: 10 + window.innerHeight * fraction,
        });
        document.dispatchEvent(new TouchEvent('touchmove', { touches: [moved], cancelable: true, bubbles: true }));
        return {
          hidden: document.getElementById('ptr-indicator').hidden,
          hint: document.getElementById('ptr-hint').textContent,
        };
      }, share);

    const release = () =>
      page.evaluate(() => {
        document.dispatchEvent(new TouchEvent('touchend', { touches: [], bubbles: true }));
      });

    await page.goto(`${origin}/web/index.html`, { waitUntil: 'load' });

    // The boot curtain hides the shell until its first page has drawn.

    await page.waitForFunction(() => !document.body.classList.contains('is-booting'));
    await page.waitForSelector('#sidebar-nav .nav-item', { state: 'attached' });

    // Only the top 40px arms the pull; lower down a drag stays an ordinary scroll.
    assert.deepEqual(
      await page.evaluate(() => {
        const at = (y) => [new Touch({ identifier: 2, target: document.body, clientX: 180, clientY: y })];
        document.dispatchEvent(new TouchEvent('touchstart', { touches: at(41), bubbles: true }));
        document.dispatchEvent(new TouchEvent('touchmove', { touches: at(300), cancelable: true, bubbles: true }));
        document.dispatchEvent(new TouchEvent('touchend', { touches: [], bubbles: true }));
        return document.getElementById('ptr-indicator').hidden;
      }),
      true,
    );

    // While armed the pull owns each move: a page listener that scrolls by hand never sees it.
    await page.evaluate(() => {
      window.__pageMoves = 0;
      document.addEventListener('touchmove', () => window.__pageMoves++);
    });

    // A short pull shows the indicator, half a screen arms the refresh, most of one the hard refresh.
    assert.deepEqual(await pull(0.3), { hidden: false, hint: 'PULL TO REFRESH' });
    assert.equal(await page.evaluate(() => window.__pageMoves), 0);
    assert.deepEqual(await pull(0.6), { hidden: false, hint: 'RELEASE TO REFRESH' });
    assert.deepEqual(await pull(0.9), { hidden: false, hint: 'HARD REFRESH' });

    // Releasing at the hard stage resets the origin's browser data and reloads past the cache.
    await page.evaluate(() => localStorage.setItem('webagent.web.theme', 'light'));
    await page.evaluate(() => localStorage.setItem('probe-key', 'should-not-survive'));
    await page.evaluate(
      () =>
        new Promise((resolve, reject) => {
          const request = indexedDB.open('webagent-probe', 1);
          request.onupgradeneeded = () => request.result.createObjectStore('rows');
          request.onsuccess = () => {
            request.result.close();
            resolve(true);
          };
          request.onerror = () => reject(request.error);
        }),
    );
    const hardNavigation = page.waitForNavigation({ waitUntil: 'load' });
    await release();
    await hardNavigation;
    assert.match(page.url(), /[?&]_=\d+/, 'the hard refresh adds a cache-buster');
    assert.equal(
      await page.evaluate(() => localStorage.getItem('webagent.web.theme')),
      null,
      'web storage was cleared',
    );
    assert.equal(
      await page.evaluate(() => localStorage.getItem('probe-key')),
      null,
      'a key outside the shell was cleared too, so the reset is not a key allowlist',
    );
    const databases = await page.evaluate(async () => {
      if (typeof indexedDB.databases !== 'function') return [];
      return (await indexedDB.databases()).map((row) => row?.name);
    });
    assert.equal(databases.includes('webagent-probe'), false, 'the IndexedDB database was deleted');
    // The HttpOnly session cookie is out of page script's reach, so the user stays signed in.
    await page.waitForFunction(
      () => document.getElementById('account-name')?.textContent === 'Administrator',
    );

    // A plain refresh keeps browser data and does not add the cache-buster.
    await page.goto(`${origin}/web/index.html`, { waitUntil: 'load' });
    // The boot curtain hides the shell until its first page has drawn.
    await page.waitForFunction(() => !document.body.classList.contains('is-booting'));
    await page.waitForSelector('#sidebar-nav .nav-item', { state: 'attached' });
    await page.evaluate(() => localStorage.setItem('webagent.web.theme', 'light'));
    assert.equal((await pull(0.6)).hint, 'RELEASE TO REFRESH');
    const softNavigation = page.waitForNavigation({ waitUntil: 'load' });
    await release();
    await softNavigation;
    assert.doesNotMatch(page.url(), /[?&]_=\d+/, 'a plain refresh has no cache-buster');
    assert.equal(
      await page.evaluate(() => localStorage.getItem('webagent.web.theme')),
      'light',
      'a plain refresh keeps browser data',
    );

    // Loading the chat page first and pressing back opens the panel instead of leaving.
    await page.goto(`${origin}/web/index.html#/chat`, { waitUntil: 'load' });
    // The boot curtain hides the shell until its first page has drawn.
    await page.waitForFunction(() => !document.body.classList.contains('is-booting'));
    await page.waitForSelector('#chat-view .chat-surface');
    await page.evaluate(() => history.back());
    await page.waitForFunction(() => window.location.hash === '#/sessions');
    // The route renders asynchronously, so wait for the header to catch up.
    await page.waitForFunction(() => document.getElementById('page-title').textContent === 'All Sessions');
    assert.equal(
      await page.locator('#page-title').textContent(),
      'All Sessions',
      'back on the chat page opens the panel',
    );

    assert.deepEqual(errors, [], `no page errors: ${errors.join(' | ')}`);
    await context.close();
  });
});

test('phone edge swipes switch between the main page and the chat, kept in the address', async () => {
  await withPage(true, async ({ browser, origin }) => {
    const context = await browser.newContext({ viewport: { width: 390, height: 844 }, hasTouch: true, isMobile: true });
    const page = await context.newPage();
    const errors = [];
    page.on('pageerror', (error) => errors.push(String(error)));
    // The release runs this beside other browser tests on a loaded machine: give each step room.
    page.setDefaultTimeout(20000);

    // Waits until the previous swipe's spring has finished and the view switch has settled: the
    // followed view carries no offset and the stage is not sliding.
    const settled = () => page.waitForFunction(() => {
      const view = document.getElementById(location.hash.startsWith('#/chat') ? 'chat-view' : 'content');
      return view && !view.style.transform && !view.style.transition
        && !document.querySelector('.shell-body')?.classList.contains('is-view-sliding')
        && !document.body.classList.contains('is-booting');
    });
    // Drags one finger from x0 to x1 at mid height and returns the followed view's offset, plus
    // where both views stood just before release: a phone swipe carries them as one strip.
    const swipe = async (x0, x1) => {
      await settled();
      return page.evaluate(([from, to]) => {
        const at = (x) => [new Touch({ identifier: 3, target: document.body, clientX: x, clientY: 400 })];
        document.dispatchEvent(new TouchEvent('touchstart', { touches: at(from), bubbles: true }));
        const steps = 8;
        for (let i = 1; i <= steps; i++) {
          const x = from + ((to - from) * i) / steps;
          document.dispatchEvent(new TouchEvent('touchmove', { touches: at(x), cancelable: true, bubbles: true }));
        }
        const view = document.getElementById(location.hash.startsWith('#/chat') ? 'chat-view' : 'content');
        const chat = document.getElementById('chat-view');
        const content = document.getElementById('content');
        // The strip writes translateX + scale inline; read both so the gap and the shrink can be
        // asserted without depending on how the rounded rect reports its box.
        const read = (element) => {
          const match = element.style.transform.match(/translateX\(([-\d.]+)px\) scale\(([\d.]+)\)/);
          return match ? { shift: Number(match[1]), scale: Number(match[2]) } : null;
        };
        const result = {
          moved: view.style.transform,
          width: innerWidth,
          gap: 20,
          chat: read(chat),
          content: read(content),
          chatDrawn: !chat.hidden && chat.getClientRects().length > 0,
          contentDrawn: !content.classList.contains('is-view-away') && content.getClientRects().length > 0,
        };
        document.dispatchEvent(new TouchEvent('touchend', { touches: [], bubbles: true }));
        return result;
      }, [x0, x1]);
    };

    await page.goto(`${origin}/web/index.html#/wiki`, { waitUntil: 'load' });
    await page.waitForFunction(() => !document.body.classList.contains('is-booting'));
    await page.waitForSelector('#sidebar-nav .nav-item', { state: 'attached' });

    // A short swipe from the right edge slides the page with the finger and springs back.
    assert.match((await swipe(385, 365)).moved, /translateX\(-\d/);
    assert.equal(await page.evaluate(() => location.hash), '#/wiki');

    // A full one switches to the chat, saving the main page beside it in the address. Both views
    // are drawn under the finger, one viewport plus the 20 px gap apart: they travel as a strip,
    // the page shrinking and dimming as it leaves while the chat grows back in.
    const toChat = await swipe(385, 200);
    assert.ok(toChat.chatDrawn && toChat.contentDrawn, `both views stay drawn ${JSON.stringify(toChat)}`);
    assert.ok(toChat.chat && toChat.content, `the strip writes its moves ${JSON.stringify(toChat)}`);
    assert.ok(Math.abs(toChat.chat.shift - toChat.content.shift - (toChat.width + toChat.gap)) <= 1, `views keep the gap ${JSON.stringify(toChat)}`);
    assert.ok(toChat.chat.scale > 0.93 && toChat.chat.scale < 1 && toChat.content.scale > 0.93 && toChat.content.scale <= 1.0001, `views shrink within bounds ${JSON.stringify(toChat)}`);
    await page.waitForFunction(() => location.hash === '#/chat');
    assert.equal(await page.evaluate(() => new URL(location.href).searchParams.get('main')), '/wiki');

    // From the chat the left edge goes back to that page, not the sidebar: the same strip the
    // other way, with the page already beside the chat.
    const toPage = await swipe(5, 200);
    assert.ok(toPage.chatDrawn && toPage.contentDrawn, `both views stay drawn going back ${JSON.stringify(toPage)}`);
    assert.ok(toPage.chat && toPage.content, `the strip writes its moves going back ${JSON.stringify(toPage)}`);
    assert.ok(Math.abs(toPage.chat.shift - toPage.content.shift - (toPage.width + toPage.gap)) <= 1, `views keep the gap going back ${JSON.stringify(toPage)}`);
    assert.ok(toPage.chat.scale < 1 && toPage.content.scale > 0.93, `one view leaves while the other arrives ${JSON.stringify(toPage)}`);
    await page.waitForFunction(() => location.hash === '#/wiki');
    assert.equal(await page.evaluate(() => document.body.classList.contains('menu-open')), false);

    // On a main page the left edge still opens the sidebar.
    await swipe(5, 300);
    await page.waitForFunction(() => document.body.classList.contains('menu-open'));
    // An open drawer still swipes away: a swipe back out from inside it closes it.
    await swipe(300, 10);
    await page.waitForFunction(() => !document.body.classList.contains('menu-open'));

    assert.deepEqual(errors, [], `no page errors: ${errors.join(' | ')}`);
    await context.close();
  });
});

// Text contrast of every painted chat surface: the text colour against the background the
// eye sees (each layer composited over the ones behind it).
async function surfaceContrast(page) {
  return page.evaluate(() => {
    // Computed palette colours come back as oklab(); a canvas pixel gives sRGB for any syntax.
    const probe = document.createElement('canvas').getContext('2d', { willReadFrequently: true });
    const parse = (value) => {
      probe.clearRect(0, 0, 1, 1);
      probe.fillStyle = value;
      probe.fillRect(0, 0, 1, 1);
      const [r, g, b, a] = probe.getImageData(0, 0, 1, 1).data;
      return { r, g, b, a: a / 255 };
    };
    const background = (node) => {
      const layers = [];
      for (let at = node; at; at = at.parentElement) {
        const colour = parse(getComputedStyle(at).backgroundColor);
        if (colour && colour.a > 0) {
          layers.push(colour);
          if (colour.a >= 1) break;
        }
      }
      let out = { r: 255, g: 255, b: 255 };
      for (const c of layers.reverse()) {
        out = { r: c.r * c.a + out.r * (1 - c.a), g: c.g * c.a + out.g * (1 - c.a), b: c.b * c.a + out.b * (1 - c.a) };
      }
      return out;
    };
    const luminance = (c) => {
      const f = (v) => {
        const x = v / 255;
        return x <= 0.03928 ? x / 12.92 : ((x + 0.055) / 1.055) ** 2.4;
      };
      return 0.2126 * f(c.r) + 0.7152 * f(c.g) + 0.0722 * f(c.b);
    };
    const nodes = document.querySelectorAll('.bubble[data-surface], .composer-surface[data-surface], .composer-btn[data-surface]');
    return [...nodes].map((node) => {
      const a = luminance(parse(getComputedStyle(node).color));
      const b = luminance(background(node));
      return { name: node.className.split(' ').slice(0, 2).join(' '), ratio: (Math.max(a, b) + 0.05) / (Math.min(a, b) + 0.05) };
    });
  });
}

// The fixture serves no sessions, so the chat attaches to none; this draws a user and an agent message.
async function drawFixtureMessages(page) {
  await page.waitForSelector('#chat-panel #chat-messages:not([data-transcript="empty"])');
  await page.evaluate(() => document.querySelector('#chat-panel #chat-messages').showTranscript([
    { id: 'fixture-1', seq: 1, role: 'user', text: 'How does a long message wrap?' },
    { id: 'fixture-2', seq: 2, role: 'assistant', text: 'A long reply wraps inside the column and never pushes the composer down.' },
  ]));
}

// 12-09 race (shell.js renderRoute): closeMenu() ran after the page loaded and shut a drawer opened
// meanwhile. The page module is served late on purpose, so the race shows on every run.
test('a sidebar opened while a slow page loads stays open once the page arrives', async () => {
  await withPage(true, async ({ browser, origin }) => {
    const context = await browser.newContext({ viewport: { width: 390, height: 844 }, hasTouch: true, isMobile: true });
    const page = await context.newPage();
    const errors = [];
    page.on('pageerror', (error) => errors.push(String(error)));
    page.setDefaultTimeout(20000);
    await page.goto(`${origin}/web/index.html#/wiki`, { waitUntil: 'load' });
    await page.waitForFunction(() => !document.body.classList.contains('is-booting'));
    await page.waitForSelector('#sidebar-nav .nav-item', { state: 'attached' });
    // Go to a page whose module is not loaded yet (served 1.5 s late), then open the sidebar the
    // way the header button does while that page is still loading.
    await page.evaluate(() => { location.hash = '#/notifications'; });
    await page.waitForFunction(() => location.hash === '#/notifications');
    await page.evaluate(() => document.dispatchEvent(new CustomEvent('shell:sidebar')));
    assert.equal(await page.evaluate(() => document.body.classList.contains('menu-open')), true, 'the drawer opened while the page loads');
    await page.waitForFunction(() => document.getElementById('page-title').textContent === 'Notifications');
    assert.equal(await page.evaluate(() => document.body.classList.contains('menu-open')), true, 'the drawer stayed open when the page arrived');
    assert.deepEqual(errors, [], `no page errors: ${errors.join(' | ')}`);
    await context.close();
  }, [], { '/web/pages/notifications/page.js': 1500 });
});

test('chat text stays readable in both themes and across a theme switch', async () => {
  await withPage(true, async ({ browser, origin }) => {
    const page = await browser.newPage({ viewport: { width: 1280, height: 900 } });
    page.setDefaultTimeout(8000);
    // Start in light, the theme the inverted ink choice broke.
    await page.addInitScript(() => localStorage.setItem('webagent.web.theme', 'light'));
    await page.goto(`${origin}/web/index.html`, { waitUntil: 'load' });
    // The boot curtain hides the shell until its first page has drawn.
    await page.waitForFunction(() => !document.body.classList.contains('is-booting'));
    await drawFixtureMessages(page);
    await page.waitForSelector('.bubble[data-surface]');
    await page.waitForSelector('.composer-surface[data-surface]');
    for (const theme of ['light', 'dark after switching', 'light after switching back']) {
      // Let the controls' 0.12s colour fade finish before measuring.
      await page.waitForTimeout(400);
      const rows = await surfaceContrast(page);
      assert.ok(rows.length >= 5, `bubbles, composer and its buttons are painted (${theme})`);
      for (const row of rows) assert.ok(row.ratio >= 4.5, `${row.name} reads at ${row.ratio.toFixed(1)}:1 in ${theme}`);
      // AI-app style: user messages are tinted bubbles, agent replies plain text on the page.
      const fills = await page.evaluate(() => {
        const of = (selector) => getComputedStyle(document.querySelector(selector)).backgroundColor;
        return {
          user: of('.bubble-user'),
          agent: of('.bubble-agent'),
          composer: of('#chat-panel .composer-surface'),
          page: getComputedStyle(document.body).backgroundColor,
        };
      });
      const userShadow = await page.$eval('.bubble-user', (node) => getComputedStyle(node).boxShadow);
      assert.match(userShadow, /inset/, `user bubbles are raised: shadow and top highlight in ${theme}`);
      // A user bubble's edge sits as far in from the right as an agent reply's text from the left.
      const insets = await page.evaluate(() => {
        const scroller = document.querySelector('#chat-panel .chat-messages');
        const box = scroller.getBoundingClientRect();
        const contentRight = box.left + scroller.clientWidth;
        const range = document.createRange();
        range.selectNodeContents(scroller.querySelector('.bubble-agent'));
        return {
          agentText: range.getBoundingClientRect().left - box.left,
          userEdge: contentRight - scroller.querySelector('.bubble-user').getBoundingClientRect().right,
        };
      });
      assert.ok(insets.userEdge > 0 && Math.abs(insets.userEdge - insets.agentText) <= 0.5, `user and agent sit evenly from their edges in ${theme} ${JSON.stringify(insets)}`);
      assert.equal(fills.agent, 'rgba(0, 0, 0, 0)', `agent replies have no bubble in ${theme} ${JSON.stringify(fills)}`);
      assert.notEqual(fills.user, fills.page, `user bubbles stand off the page in ${theme} ${JSON.stringify(fills)}`);
      assert.notEqual(fills.user, fills.composer, `user bubbles differ from the composer in ${theme} ${JSON.stringify(fills)}`);
      // padding_top_px spaces the transcript under the header; padding_bottom_px is the gap above the composer's top edge.
      const pads = await page.$eval('#chat-panel .chat-messages-inner', (node) => [getComputedStyle(node).paddingTop, getComputedStyle(node).paddingBottom,
        `${document.querySelector('#chat-panel #composer').offsetHeight + 80}px`]);
      assert.deepEqual(pads.slice(0, 2), ['24px', pads[2]], `transcript padding comes from config in ${theme}`);
      // fade_top_px / fade_bottom_px mask the scroll's edges.
      const mask = await page.$eval('#chat-panel .chat-messages', (node) => getComputedStyle(node).maskImage || getComputedStyle(node).webkitMaskImage);
      assert.ok(mask.includes('20px') && mask.includes('calc(100% - 60px)'), `the transcript fades at both edges in ${theme}: ${mask}`);
      // The theme choice lives in the sidebar's account section.
      await page.click('#account-button');
      await page.click(`#account-panel [data-theme="${theme.startsWith('light') ? 'dark' : 'light'}"]`);
      await page.click('#account-button');
    }
    await page.close();
  });
});

test('with no chat config the composer and bubbles use the coded defaults', async () => {
  const missing = ['/config/web/chat/chat-footer.json', '/config/web/chat/chat-messages.json', '/config/web/styles.json'];
  await withPage(true, async ({ browser, origin }) => {
    const page = await browser.newPage({ viewport: { width: 1280, height: 900 } });
    page.setDefaultTimeout(8000);
    await page.goto(`${origin}/web/index.html`, { waitUntil: 'load' });
    // The boot curtain hides the shell until its first page has drawn.
    await page.waitForFunction(() => !document.body.classList.contains('is-booting'));
    await page.waitForSelector('.composer-surface .composer-input');
    await drawFixtureMessages(page);
    // Show the stop button as during a live run, so every button is measured.
    await page.evaluate(() => document.body.classList.add('session-live'));
    const buttons = await page.$$eval('.composer-surface .composer-btn', (nodes) => nodes.length);
    assert.ok(buttons >= 2, `the built-in composer layout has its buttons (${buttons})`);
    // With no config the bubbles are transparent and the composer/header controls use the coded
    // floating tinted default; all are borderless and in the theme's text colour. The controls
    // fade their fill in over 0.12s on mount, so let that finish before measuring.
    await page.waitForTimeout(400);
    const looks = await page.$$eval('.bubble, .composer-btn', (nodes) => {
      const pageFill = getComputedStyle(document.body).backgroundColor;
      const ink = getComputedStyle(document.body).getPropertyValue('--fg-1').trim();
      const probe = document.createElement('span');
      probe.style.color = ink;
      document.body.append(probe);
      const expected = getComputedStyle(probe).color;
      probe.remove();
      return nodes.map((node) => {
        const style = getComputedStyle(node);
        const button = node.classList.contains('composer-btn');
        const box = node.getBoundingClientRect();
        return {
          fill: style.backgroundColor,
          pageFill,
          wantFill: button ? null : 'rgba(0, 0, 0, 0)',
          round: !button || Math.abs(parseFloat(style.borderTopLeftRadius) - box.width / 2) <= 0.5,
          border: style.borderTopStyle,
          colour: style.color,
          expected,
        };
      });
    });
    assert.ok(looks.length > 2, 'bubbles and buttons are rendered');
    // A surface with no fill of its own paints nothing, even inside a filled one.
    // With no config the transcript has no top padding, and the last message sits right on the composer's top edge.
    const pads = await page.$eval('.chat-messages-inner', (node) => [getComputedStyle(node).paddingTop, getComputedStyle(node).paddingBottom,
      `${document.querySelector('#composer').offsetHeight}px`]);
    assert.deepEqual(pads.slice(0, 2), ['0px', pads[2]], 'no config means no gap beyond the composer');
    const mask = await page.$eval('.chat-messages', (node) => getComputedStyle(node).maskImage || getComputedStyle(node).webkitMaskImage);
    assert.equal(mask, 'none', 'no config means no fade');
    const inputFill = await page.$eval('.composer-input', (node) => getComputedStyle(node).backgroundColor);
    assert.equal(inputFill, 'rgba(0, 0, 0, 0)', 'the input does not repaint the bar fill');
    // Every bubble's corner is half a one-line bubble's height, so a single line is a pill.
    const corners = await page.$$eval('.bubble', (nodes) =>
      nodes.map((node) => {
        const style = getComputedStyle(node);
        const oneLine = parseFloat(style.lineHeight) + 2 * parseFloat(style.paddingTop);
        return { radius: parseFloat(style.borderTopLeftRadius), half: oneLine / 2 };
      }),
    );
    for (const corner of corners) {
      assert.ok(Math.abs(corner.radius - corner.half) <= 0.5, `pill corner: ${JSON.stringify(corner)}`);
    }
    for (const look of looks) {
      if (look.wantFill === null) {
        assert.notEqual(look.fill, look.pageFill, `control uses coded default surface: ${JSON.stringify(look)}`);
        assert.match(look.fill, /0\.5\)?$/, `control fill is semi-transparent: ${JSON.stringify(look)}`);
      } else {
        assert.equal(look.fill, look.wantFill, `fill: ${JSON.stringify(look)}`);
      }
      assert.ok(look.round, `buttons are circles: ${JSON.stringify(look)}`);
      assert.equal(look.border, 'none', `no border: ${JSON.stringify(look)}`);
      assert.equal(look.colour, look.expected, `theme text colour: ${JSON.stringify(look)}`);
    }
    await page.close();
  }, missing);
});

test('the sidebar says when agents fail to load, retries, and shows an empty list without fake agents', async () => {
  await withPage(false, async ({ browser, origin }) => {
    for (const [width, touch] of [[1280, false], [390, true]]) {
      const context = await browser.newContext({ viewport: { width, height: touch ? 844 : 900 }, hasTouch: touch, isMobile: touch });
      const page = await context.newPage();
      const errors = [];
      page.on('pageerror', (error) => errors.push(String(error)));
      page.setDefaultTimeout(8000);
      let fail = true;
      await page.route('**/api/v3/models/agents', (route) => (fail
        ? route.fulfill({ status: 500, contentType: 'application/json', body: '{"error":"down"}' })
        : route.fulfill({ status: 200, contentType: 'application/json', body: '{"agents":[]}' })));
      await page.goto(`${origin}/web/index.html`, { waitUntil: 'load' });
      await page.waitForFunction(() => !document.body.classList.contains('is-booting'));
      if (touch) {
        await page.click('#sidebar-button');
        await page.waitForFunction(() => document.querySelector('#sidebar').getBoundingClientRect().x >= 0);
      }
      const note = page.locator('#sidebar-nav .nav-note');
      await note.waitFor();
      assert.match(await note.textContent(), /Couldn't load agents/, `error note (${width}px)`);
      assert.equal(await page.locator('#sidebar-nav .nav-label', { hasText: /Code Reviewer|Draft Writer/ }).count(), 0, 'no fake agents');
      const box = await note.boundingBox();
      const side = await page.locator('#sidebar').boundingBox();
      assert.ok(box.x >= side.x && box.x + box.width <= side.x + side.width + 0.5, `note stays inside the sidebar (${width}px)`);
      fail = false;
      await note.locator('.nav-retry').click();
      await page.waitForFunction(() => /No agents yet/.test(document.querySelector('#sidebar-nav .nav-note')?.textContent || ''));
      assert.equal(await page.locator('#sidebar-nav .nav-retry').count(), 0, 'Retry goes once agents load');
      assert.deepEqual(errors, [], `no page errors: ${errors.join(' | ')}`);
      await context.close();
    }
  });
});
