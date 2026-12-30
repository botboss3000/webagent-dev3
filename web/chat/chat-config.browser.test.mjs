// Browser fixture: the chat paints the look of the agent it is mounted for, and a different agent
// replaces it without a page reload. The server route is a stand-in that resolves the real
// config/web/chat files the way the Rust route does (common, then the profile, then the agent's
// overlay) and answers 304 on a repeat. It proves, in Chromium at a phone and a desktop size:
//   - first paint is the agent's own bubble and composer colour, the app's value for another agent;
//   - the request carries agent and profile, and no request goes to /ui/;
//   - switching agents and back repaints, and the way back revalidates with If-None-Match;
//   - a { light, dark } pair follows the theme when it changes, and an unset key paints nothing.
import test from 'node:test';
import assert from 'node:assert/strict';
import { createServer } from 'node:http';
import { createHash } from 'node:crypto';
import { readFile } from 'node:fs/promises';
import { fileURLToPath } from 'node:url';
import path from 'node:path';

const ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..', '..');
const TYPES = { '.html': 'text/html; charset=utf-8', '.css': 'text/css', '.js': 'text/javascript; charset=utf-8', '.mjs': 'text/javascript; charset=utf-8', '.json': 'application/json', '.svg': 'image/svg+xml' };
const FILES = ['chat-footer', 'chat-header', 'chat-messages', 'chat-scroll', 'chat-session', 'chat-shell', 'screen-wake'];

// The app's files, reduced to what this fixture exercises. The UI-test container mounts only the web
// tree, so the real config/web/chat files are not there to read; the shapes are the same as theirs
// (common, then one block per profile) and the stand-in route resolves them the way the Rust route does.
const BASE = {
  'chat-shell': { common: { surface: { style: 'plain' }, widths: { content_max_width: '1000px' } }, desktop: {}, mobile: { widths: { content_max_width: '100%' } }, widget: {} },
  'chat-header': { common: { rows: [{ left: [], center: [], right: ['session-title'] }, { left: [], center: [], right: [] }, { left: [], center: [], right: [] }], controls: {} }, desktop: {}, mobile: {}, widget: {} },
  'chat-footer': {
    common: {
      surface: { style: 'plain', fill: 'page', ink: 'theme' },
      controls: {},
      idle: { rows: { 1: { left: [], center: ['input'], right: ['send'] } } },
      active: { rows: { 1: { left: [], center: ['input'], right: [] }, 2: { left: [], center: [], right: ['send'] } } },
    },
    desktop: {}, mobile: {}, widget: {},
  },
  'chat-messages': {
    common: {
      user: { surface: { style: 'plain', fill: 'tint', ink: 'auto' } },
      agent: { surface: { style: 'plain', fill: null, ink: 'inherit' } },
      kinds: {}, gutters: {},
    },
    desktop: {}, mobile: {}, widget: {},
  },
  'chat-sessions': { common: { menu: { order: ['pin'] }, swipe: { order: ['pin'] } }, desktop: {}, mobile: {}, widget: {} },
  'chat-scroll': { common: { user_turn_anchor: { enabled: true } }, desktop: {}, mobile: {}, widget: {} },
  'chat-session': { common: { zoom: {} }, desktop: {}, mobile: {}, widget: {} },
  'screen-wake': { common: { screen_display: { enabled: true } }, desktop: {}, mobile: {}, widget: {} },
};

// What each fixture agent saved: a user bubble colour pair, and for one a composer bar colour.
const OVERLAYS = {
  'fixture-a': { 'chat-messages': { user: { surface: { style: 'plain', fill: { light: '#2563eb', dark: '#7c3aed' }, ink: 'auto' } } } },
  'fixture-b': {
    'chat-messages': { user: { surface: { style: 'plain', fill: { light: '#16a34a', dark: '#b45309' }, ink: 'auto' } } },
    'chat-footer': { surface: { style: 'plain', fill: { light: '#fde68a', dark: '#78350f' }, ink: 'auto' } },
  },
};

// The landing-page chat styles (web/pages/new-agent/templates): each is an agent here, its overlay laid
// over the files its parts live in, as the server resolves it (common, then the profile).
const TEMPLATES = path.join(ROOT, 'web/pages/new-agent/templates');
const STYLES = JSON.parse(await readFile(path.join(TEMPLATES, 'index.json'), 'utf8')).templates.map((entry) => entry.id);
const PART_FILE = { appearance: 'chat-shell', frame: 'chat-shell', header: 'chat-header', composer: 'chat-footer', controls: 'chat-footer', chips: 'chat-footer', 'bubble.agent': 'chat-messages', 'bubble.user': 'chat-messages' };
const STYLE_OVERLAYS = Object.fromEntries(await Promise.all(STYLES.map(async (id) => [id, JSON.parse(await readFile(path.join(TEMPLATES, id + '.json'), 'utf8')).overlay])));
function styleOverlay(agent, file, profile) {
  let out;
  for (const [part, layers] of Object.entries(STYLE_OVERLAYS[agent] || {})) {
    if (PART_FILE[part] === file) out = merge(merge(out || {}, layers.common), layers[profile]);
  }
  return out;
}

const merge = (base, over) => {
  if (over === null || over === undefined) return base;
  if (Array.isArray(over) || typeof over !== 'object') return over;
  const out = { ...(base || {}) };
  for (const [key, value] of Object.entries(over)) out[key] = merge(base?.[key], value);
  return out;
};

const PAGE = `<!doctype html><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1">
<link rel="stylesheet" href="/web/shell/tokens.css"><link rel="stylesheet" href="/web/chat/chat.css">
<link rel="stylesheet" href="/web/chat/header/header.css"><link rel="stylesheet" href="/web/chat/composer/composer.css">
<link rel="stylesheet" href="/web/components/control-box/control-box.css">
<script src="/web/vendor/marked.min.js"></script><script src="/web/vendor/purify.min.js"></script>
<body><div id="chat-panel" style="height:100vh;display:flex;flex-direction:column"></div>
<script type="module">
import { mountChat } from '/web/chat/chat.js';
window.mountChat = mountChat;
window.ready = true;
</script>`;

async function withPage(viewport, run) {
  const requests = [];
  const server = createServer(async (request, response) => {
    const url = new URL(request.url, 'http://127.0.0.1');
    requests.push({ path: url.pathname, query: url.search, tag: request.headers['if-none-match'] || null });
    if (url.pathname === '/favicon.ico') { response.writeHead(204); return response.end(); }
    if (url.pathname === '/') { response.writeHead(200, { 'content-type': TYPES['.html'] }); return response.end(PAGE); }
    // The other two files the chat reads outside web/: the shared style recipes and the touch feedback.
    if (url.pathname === '/config/web/styles.json') { response.writeHead(200, { 'content-type': TYPES['.json'] }); return response.end(JSON.stringify({ styles: { flat: { elevation: 0 } } })); }
    if (url.pathname === '/api/v3/auth/me') { response.writeHead(200, { 'content-type': TYPES['.json'] }); return response.end(JSON.stringify({ is_admin: false })); }
    if (url.pathname === '/config/ui/vibrate.json') { response.writeHead(200, { 'content-type': TYPES['.json'] }); return response.end(JSON.stringify({ enabled: false, duration_ms: 0 })); }
    const named = url.pathname.match(/^\/config\/web\/chat\/((?:chat|screen)-[a-z]+)\.json$/);
    if (named) {
      const [agent, profile] = [url.searchParams.get('agent'), url.searchParams.get('profile')];
      const document = BASE[named[1]];
      if (!document) { requests.push({ path: url.pathname, missing: true }); response.writeHead(404); return response.end('{}'); }
      let flat = merge(document.common || {}, profile ? document[profile] : {});
      for (const key of ['_instructions', 'version', 'components']) delete flat[key];
      flat = merge(flat, OVERLAYS[agent]?.[named[1]] || styleOverlay(agent, named[1], profile));
      const body = JSON.stringify(flat);
      const tag = `"${createHash('sha256').update(body).digest('hex').slice(0, 16)}"`;
      const headers = { 'content-type': 'application/json', etag: tag, 'cache-control': 'private, no-cache', vary: 'cookie' };
      if (request.headers['if-none-match'] === tag) { response.writeHead(304, headers); return response.end(); }
      response.writeHead(200, headers);
      return response.end(body);
    }
    try {
      const file = path.join(ROOT, path.normalize(url.pathname));
      if (!file.startsWith(ROOT)) throw new Error('outside');
      const bytes = await readFile(file);
      response.writeHead(200, { 'content-type': TYPES[path.extname(file)] || 'application/octet-stream' });
      response.end(bytes);
    } catch { requests.push({ path: url.pathname, missing: true }); response.writeHead(404); response.end('{}'); }
  });
  await new Promise((resolve) => server.listen(0, '127.0.0.1', resolve));
  let browser = null;
  try {
    const { chromium } = await import(process.env.PLAYWRIGHT_MODULE || 'playwright');
    browser = await chromium.launch({ headless: true, executablePath: process.env.CHROMIUM_PATH, args: ['--no-sandbox'] });
    const page = await (await browser.newContext({ viewport })).newPage();
    const errors = [];
    page.on('pageerror', (error) => errors.push(error.message));
    page.on('console', (message) => { if (message.type() === 'error') errors.push(message.text()); });
    await page.goto(`http://127.0.0.1:${server.address().port}/`);
    await page.waitForFunction(() => window.ready === true);
    await run(page, requests, errors);
  } finally {
    await browser?.close();
    await new Promise((resolve) => server.close(resolve));
  }
}

const TRANSPORT = 'window.__transport = { connect: false, request: async () => ({}), createStream: () => ({ close() {} }), resolveAsset: async (url) => url, get me() { return {}; } };';

// Mounts the chat for `agent`, shows a user and an agent message, and reports what was painted.
const mount = (page, mountName, agent) => page.evaluate(async ({ mountName, agent, TRANSPORT }) => {
  eval(TRANSPORT);
  const host = document.querySelector('#chat-panel');
  await window.mountChat(host, mountName, agent, window.__transport);
  host.querySelector('#chat-messages').showTranscript([
    { id: 'm1', role: 'user', content: 'hello', seq: 1 },
    { id: 'm2', role: 'assistant', content: 'hi there', seq: 2 },
  ]);
  return null;
}, { mountName, agent, TRANSPORT });

const paint = (page) => page.evaluate(() => {
  const read = (selector) => document.querySelector(selector)?.style.getPropertyValue('--surface-fill') || null;
  const surface = document.querySelector('.composer-surface');
  const surfaceStyle = surface ? getComputedStyle(surface) : null;
  return { user: read('.bubble-user'), agent: read('.bubble-agent'), bar: read('.composer-surface'), overflow: surfaceStyle?.overflow, radius: surfaceStyle?.borderRadius, clipPath: surfaceStyle?.clipPath, profile: document.querySelector('#chat-panel').dataset.profile, agentId: document.querySelector('#chat-panel').dataset.chatAgent };
});

for (const [name, viewport, mountName] of [['desktop', { width: 1200, height: 800 }, 'desktop'], ['phone', { width: 390, height: 844 }, 'mobile']]) {
  test(`${name}: first paint is the agent's look, a switch repaints, the way back revalidates`, async () => {
    await withPage(viewport, async (page, requests, errors) => {
      await page.emulateMedia({ colorScheme: 'dark' });
      await page.evaluate(() => document.body.classList.remove('light-mode'));
      await mount(page, mountName, 'fixture-a');
      let now = await paint(page);
      assert.equal(now.user, '#7c3aed', 'the saved dark side of the user bubble');
      assert.equal(now.profile, mountName);
      assert.equal(now.agentId, 'fixture-a');
      assert.equal(now.overflow, 'hidden', 'composer content stays inside the surface boundary');
      assert.notEqual(now.radius, '0px', 'composer surface keeps a rounded boundary');
      assert.match(now.clipPath, /^inset\(0px round [^\)]+\)$/, 'composer content uses an explicit rounded clip');
      const asked = requests.filter((entry) => entry.path.startsWith('/config/web/chat/chat-messages'));
      assert.ok(asked.some((entry) => entry.query.includes('agent=fixture-a') && entry.query.includes(`profile=${mountName}`)), JSON.stringify(asked));

      await mount(page, mountName, 'fixture-b');
      now = await paint(page);
      assert.equal(now.user, '#b45309', 'another agent, its own colour, no reload');
      assert.ok(now.bar && now.bar !== 'transparent', 'the second agent also restyles the composer bar');

      const before = requests.length;
      await mount(page, mountName, 'fixture-a');
      now = await paint(page);
      assert.equal(now.user, '#7c3aed', 'back to the first agent');
      const again = requests.slice(before).filter((entry) => entry.path.endsWith('chat-messages.json') && entry.query.includes('agent=fixture-a'));
      assert.ok(again.length >= 1, 'the way back revalidated with the server');

      // A pair follows the theme when it changes.
      await page.evaluate(() => document.body.classList.add('light-mode'));
      await page.waitForFunction(() => document.querySelector('.bubble-user')?.style.getPropertyValue('--surface-fill') === '#2563eb');

      assert.equal(requests.filter((entry) => entry.path.startsWith('/ui/')).length, 0, 'no /ui/ request');
      assert.deepEqual(errors, [], JSON.stringify(requests.filter((entry) => entry.missing)));
    });
  });
}

test('nothing of the chat shows until every part of it is configured', async () => {
  await withPage({ width: 390, height: 844 }, async (page, requests, errors) => {
    // The agent's identity answers late: the shell, header and composer are already in the page.
    const early = await page.evaluate(async () => {
      let release;
      const held = new Promise((resolve) => { release = resolve; });
      const transport = { connect: false, request: async () => { await held; return {}; }, createStream: () => ({ close() {} }), resolveAsset: async (url) => url, me: {} };
      const host = document.querySelector('#chat-panel');
      const mounted = window.mountChat(host, 'mobile', 'fixture-b', transport);
      while (!host.querySelector('#composer .composer-surface')) await new Promise((resolve) => setTimeout(resolve, 10));
      await new Promise((resolve) => setTimeout(resolve, 100));
      const composer = host.querySelector('#composer');
      const before = { visibility: getComputedStyle(composer).visibility, configuring: host.dataset.chatConfiguring || null };
      release();
      await mounted;
      return { before, after: getComputedStyle(composer).visibility };
    });
    assert.equal(early.before.visibility, 'hidden', 'the composer is hidden while the chat is still configuring');
    assert.equal(early.before.configuring, 'yes');
    assert.equal(early.after, 'visible', 'the chat shows once configured');
    assert.deepEqual(errors, [], JSON.stringify(requests.filter((entry) => entry.missing)));
  });
});

test('an agent with no overlay gets the app\'s own bubble paint, never an error', async () => {
  await withPage({ width: 1200, height: 800 }, async (page, requests, errors) => {
    await mount(page, 'desktop', 'fixture-none');
    const now = await paint(page);
    assert.notEqual(now.user, '#7c3aed');
    assert.deepEqual(errors, [], JSON.stringify(requests.filter((entry) => entry.missing)));
    assert.equal(requests.filter((entry) => entry.path.startsWith('/ui/')).length, 0);
  });
});

test('redrawing the same session keeps unchanged rows and a panel being typed in', async () => {
  await withPage({ width: 390, height: 844 }, async (page, requests, errors) => {
    await mount(page, 'mobile', 'fixture-a');
    const result = await page.evaluate(() => {
      const panel = document.querySelector('#chat-panel');
      const host = panel.querySelector('#chat-messages');
      const list = host.querySelector('.chat-messages-inner') || host;
      panel.dataset.session = 's1';
      host.showTranscript([
        { id: 'm1', role: 'user', content: 'hello', seq: 1 },
        { id: 'm2', role: 'assistant', content: 'hi there', seq: 2 },
        { id: 'm3', role: 'assistant', content: 'undone soon', seq: 3 },
      ]);
      const card = document.createElement('div');
      card.className = 'chat-panel-card';
      card.dataset.componentId = 'c1';
      const field = document.createElement('textarea');
      card.append(field);
      list.append(card);
      field.focus();
      field.value = 'half typed';
      const row = (id) => list.querySelector(`[data-public-id="${id}"]`);
      const [m1, m2] = [row('m1'), row('m2')];
      host.showTranscript([
        { id: 'm1', role: 'user', content: 'hello', seq: 1 },
        { id: 'm2', role: 'assistant', content: 'hi there, edited', seq: 2 },
        { id: 'm4', role: 'assistant', content: 'new', seq: 4 },
      ]);
      return {
        keptUnchanged: row('m1') === m1, replacedChanged: Boolean(row('m2')) && row('m2') !== m2,
        removed: !row('m3'), added: Boolean(row('m4')), cardKept: card.isConnected,
        value: field.value, focused: document.activeElement === field,
      };
    });
    assert.deepEqual(result, { keptUnchanged: true, replacedChanged: true, removed: true, added: true, cardKept: true, value: 'half typed', focused: true });
    assert.deepEqual(errors, [], JSON.stringify(requests.filter((entry) => entry.missing)));
  });
});

test('a panel field keeps focus and text while messages and activity arrive below it', async () => {
  await withPage({ width: 390, height: 844 }, async (page, requests, errors) => {
    await mount(page, 'mobile', 'fixture-a');
    const results = await page.evaluate(async () => {
      const panel = document.querySelector('#chat-panel');
      const host = panel.querySelector('#chat-messages');
      const list = host.querySelector('.chat-messages-inner') || host;
      panel.dataset.session = 's1';
      host.showTranscript([{ id: 'm1', role: 'user', content: 'show me a panel', seq: 1, run_id: 'r1' }]);
      const card = document.createElement('div');
      card.className = 'chat-panel-card';
      Object.assign(card.dataset, { componentId: 'c1', componentRun: 'r1', componentAfter: '1', componentCreated: '1' });
      const textarea = document.createElement('textarea');
      const comment = document.createElement('input');
      const select = document.createElement('select');
      select.append(new Option('Red'), new Option('Blue'));
      card.append(textarea, comment, select);
      // An activity group between the run's row and its panel, as a live run draws it.
      const group = document.createElement('div');
      group.className = 'activity-group';
      list.append(group, card);
      const out = [];
      let seq = 2;
      for (const [name, field, value] of [['textarea', textarea, 'half typed'], ['comment', comment, 'a comment'], ['select', select, 'Blue']]) {
        field.focus();
        field.value = value;
        for (let i = 0; i < 3; i++, seq++) {
          host.addMessage({ id: `m${seq}`, role: 'assistant', content: `poem line ${seq}`, seq, run_id: 'r2' });
          await new Promise((resolve) => requestAnimationFrame(resolve));
        }
        out.push({ name, focused: document.activeElement === field, value: field.value, sameCard: card.isConnected && list.contains(card) });
      }
      return out;
    });
    for (const result of results) assert.deepEqual(result, { name: result.name, focused: true, value: result.value, sameCard: true }, JSON.stringify(result));
    assert.deepEqual(results.map((r) => r.value), ['half typed', 'a comment', 'Blue']);
    assert.deepEqual(errors, [], JSON.stringify(requests.filter((entry) => entry.missing)));
  });
});

test('every file the mount reads is asked with its profile', async () => {
  await withPage({ width: 1200, height: 800 }, async (page, requests) => {
    await mount(page, 'desktop', 'fixture-a');
    for (const file of FILES) {
      const seen = requests.filter((entry) => entry.path === `/config/web/chat/${file}.json`);
      assert.ok(seen.length >= 1 && seen.every((entry) => entry.query.includes('profile=desktop')), `${file}: ${JSON.stringify(seen)}`);
    }
  });
});

// Every chat style keeps the demo's geometry: the header band, its divider and a docked message box
// reach the card's edges (or its inset frame line), the divider line sits on the message box's top
// edge with no strip of transcript between them, and text, chips and buttons keep off the border.
for (const [name, viewport, mountName] of [['desktop', { width: 620, height: 800 }, 'desktop'], ['phone', { width: 390, height: 844 }, 'mobile']]) {
  test(`${name}: every chat style's header, messages and message box meet the card's edges evenly`, async () => {
    await withPage(viewport, async (page, requests, errors) => {
      for (const id of STYLES) {
        await mount(page, mountName, id);
        await page.waitForFunction(() => document.querySelector('.chat-head-grid')?.style.padding && document.querySelector('.composer-surface')?.dataset.shape);
        const at = await page.evaluate(() => {
          const card = document.querySelector('.chat-surface');
          const style = getComputedStyle(card);
          const box = card.getBoundingClientRect();
          const border = parseFloat(style.borderLeftWidth) || 0;
          const inset = parseFloat(style.getPropertyValue('--card-inset')) || 0;
          // How far each side of a part sits from the inner edge of the card's border.
          const sides = (selector) => {
            const node = document.querySelector(selector);
            if (!node) return null;
            const rect = node.getBoundingClientRect();
            return [rect.left - box.left - border, box.right - border - rect.right].map((value) => Math.round(value * 10) / 10);
          };
          const edges = (selector) => {
            const node = document.querySelector(selector);
            if (!node) return null;
            const rect = node.getBoundingClientRect();
            return { top: Math.round(rect.top * 10) / 10, bottom: Math.round(rect.bottom * 10) / 10 };
          };
          return {
            inset, border, shape: document.querySelector('.composer-surface').dataset.shape,
            head: sides('.chat-panel-head'), headLine: sides('.chat-head-divider'), messages: sides('.chat-messages'), bar: sides('.composer-surface'),
            barLine: sides('.composer-divider'), barEdges: edges('.composer-surface'), lineEdges: edges('.composer-divider'),
            user: sides('.bubble-user'), shelf: sides('[data-chat-control="session-title"]'), send: sides('.composer-btn-send'),
            headFill: getComputedStyle(document.querySelector('.chat-panel-head')).backgroundColor, ink: card.hasAttribute('data-card-ink'),
          };
        });
        const near = (value, want, what) => assert.ok(Math.abs(value - want) <= 1, `${id}: ${what} is ${value}px from the edge, not ${want}px`);
        for (const part of ['head', 'messages']) for (const side of at[part]) near(side, at.inset, part);
        for (const line of ['headLine', 'barLine']) if (at[line]) near(at[line][0], at[line][1], line + ' left and right');
        for (const side of at.bar) near(side, at.shape === 'docked' ? at.inset : at.inset + 12, 'message box');
        if (at.lineEdges) {
          const gap = Math.round((at.barEdges.top - at.lineEdges.bottom) * 10) / 10;
          assert.ok(Math.abs(gap) <= 1, `${id}: the divider line sits ${gap}px above the message box, not on its top edge`);
        }
        assert.ok(at.user[1] >= at.inset + 12, `${id}: your messages keep off the edge (${at.user[1]}px)`);
        if (at.shelf) assert.ok(at.shelf[1] >= at.inset + 12, `${id}: the header's button keeps off the edge (${at.shelf[1]}px)`);
        assert.ok(at.send[1] >= at.inset + 8, `${id}: Send keeps off the edge (${at.send[1]}px)`);
        assert.doesNotMatch(at.headFill, /, 0\)$|transparent/, `${id}: messages never show through the header`);
        assert.ok(at.ink, `${id}: rows on the card use the card's own ink`);
      }
      assert.deepEqual(errors, [], JSON.stringify(requests.filter((entry) => entry.missing)));
    });
  });
}
