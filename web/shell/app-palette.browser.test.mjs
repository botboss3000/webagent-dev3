// Browser fixture: the app's sidebar, page and cards take the colours of the agent mounted in the
// chat, at phone and desktop size in both themes, while the chat keeps its own look and a corner
// chat, or a reload, changes nothing.
import test from 'node:test';
import assert from 'node:assert/strict';
import { createServer } from 'node:http';
import { readFile } from 'node:fs/promises';
import { fileURLToPath } from 'node:url';
import path from 'node:path';
import { paletteOf } from './app-palette.js';

const ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..', '..');
const TYPES = { '.css': 'text/css', '.js': 'text/javascript', '.mjs': 'text/javascript', '.html': 'text/html', '.json': 'application/json', '.svg': 'image/svg+xml' };
const fill = { light: '#ffe2d3', dark: '#2b1a12' };
const accent = { light: '#e8553e', dark: '#ff7a5c' };
const shell = (agent) => ({
  surface: { style: 'plain', fill: agent === 'coral' ? fill : { light: '#ffffff', dark: 'elev' }, margin_px: 8 },
  surround: { background: 'page' }, theme: {},
  appearance: { theme: agent === 'coral' ? { accent } : {} },
});
const rows = [1, 2, 3].map(() => ({ left: [], center: [], right: [] }));
const FILES = { 'chat-header': { rows, controls: {} }, 'chat-messages': { user: { surface: { fill: 'tint' } }, agent: { surface: { fill: null } }, kinds: {}, gutters: {} } };
const PAGE = `<!doctype html><meta name="viewport" content="width=device-width,initial-scale=1">
<link rel="stylesheet" href="/web/shell/tokens.css"><link rel="stylesheet" href="/web/shell/shell.css">
<link rel="stylesheet" href="/web/components/button/button.css"><link rel="stylesheet" href="/web/components/card/card.css"><link rel="stylesheet" href="/web/chat/chat.css">
<style>* { transition: none !important; }</style>
<script src="/web/vendor/marked.min.js"></script><script src="/web/vendor/purify.min.js"></script>
<body><aside id="sidebar">Sidebar</aside><main><div class="card">Card</div><button class="btn btn-primary">Save</button></main>
<div id="stage" style="height:400px"></div><div id="corner" data-chat-secondary="true" style="height:200px"></div>
<script type="module">
import { installAppPalette } from '/web/shell/app-palette.js';
import { mountChat } from '/web/chat/chat.js';
installAppPalette(); window.first = document.body.style.getPropertyValue('--bg-elev');
window.said = 0; document.addEventListener('chat:look-applied', () => { window.said += 1; });
window.mount = async (id, agent, profile, open = true) => {
  const before = window.said;
  await mountChat(document.getElementById(id), profile, agent, null, null, { name: agent }, !open);
  while (open && window.said === before) await new Promise((resolve) => setTimeout(resolve, 10));
};
window.ready = true;
</script>`;

for (const [name, viewport, profile] of [['desktop', { width: 1280, height: 900 }, 'desktop'], ['phone', { width: 390, height: 844 }, 'mobile']]) {
  for (const mode of ['light', 'dark']) {
    test(`${name} ${mode}: the app follows the open chat's colours`, async () => {
      const server = createServer(async (request, response) => {
        const url = new URL(request.url, 'http://127.0.0.1');
        const send = (body, type = 'application/json') => { response.writeHead(200, { 'content-type': type }); response.end(body); };
        if (url.pathname === '/') return send(PAGE, 'text/html');
        const chat = url.pathname.match(/^\/config\/web\/chat\/([a-z-]+)\.json$/)?.[1];
        if (chat) return send(JSON.stringify(chat === 'chat-shell' ? shell(url.searchParams.get('agent')) : FILES[chat] || {}));
        try {
          const file = path.join(ROOT, path.normalize(url.pathname));
          if (!url.pathname.startsWith('/web/')) throw new Error('not a file');
          return send(await readFile(file), TYPES[path.extname(file)] || 'application/octet-stream');
        } catch { return send('{}'); }
      });
      await new Promise((resolve) => server.listen(0, '127.0.0.1', resolve));
      let browser = null;
      try {
        const { chromium } = await import(process.env.PLAYWRIGHT_MODULE || 'playwright');
        browser = await chromium.launch({ headless: true, executablePath: process.env.CHROMIUM_PATH, args: ['--no-sandbox'] });
        const page = await (await browser.newContext({ viewport, reducedMotion: 'reduce' })).newPage();
        const errors = [];
        page.on('pageerror', (error) => errors.push(error.message));
        const open = async () => {
          await page.goto(`http://127.0.0.1:${server.address().port}/`);
          await page.waitForFunction(() => window.ready === true);
          await page.evaluate((light) => document.body.classList.toggle('light-mode', light), mode === 'light');
          // Class observers repaint in a microtask; one frame later the colours are in.
          await page.evaluate(() => new Promise((resolve) => requestAnimationFrame(resolve)));
        };
        const read = () => page.evaluate(() => {
          const paint = (selector, property = 'backgroundColor') => {
            const brush = document.createElement('canvas').getContext('2d');
            brush.fillStyle = getComputedStyle(document.querySelector(selector))[property];
            brush.fillRect(0, 0, 1, 1);
            return `#${[...brush.getImageData(0, 0, 1, 1).data].slice(0, 3).map((part) => part.toString(16).padStart(2, '0')).join('')}`;
          };
          const token = (selector, value) => getComputedStyle(document.querySelector(selector)).getPropertyValue(value).trim();
          return { sidebar: paint('#sidebar'), page: token('body', '--bg-0'), button: paint('.btn-primary'), card: paint('.card'),
            surround: document.querySelector('#stage .chat-surface') ? paint('#stage') : null,
            chatTint: document.querySelector('#stage .chat-surface') ? token('#stage', '--bg-tint') : null };
        });
        await open();
        const plain = await read();
        await page.evaluate((p) => window.mount('stage', 'plain', p), profile);
        const neutral = await read();
        assert.equal(neutral.page, plain.page, 'the default agent keeps the app page colour');
        assert.equal(neutral.button, plain.button, 'and the app accent');

        await page.evaluate((p) => window.mount('stage', 'coral', p), profile);
        const coral = await read();
        assert.equal(coral.sidebar, fill[mode], 'the sidebar takes the chat card colour');
        assert.equal(coral.card, fill[mode], 'and so do cards');
        assert.equal(coral.button, paletteOf({ panel: fill[mode], accent: accent[mode] }, mode)['--brand'], 'filled buttons take the accent');
        assert.notEqual(coral.page, coral.sidebar, 'the page stays a second tone');
        assert.equal(coral.surround, coral.page, 'the page shows round the chat card');
        assert.equal(coral.chatTint, neutral.chatTint, 'the chat keeps its own neutral tones');

        await page.evaluate(() => window.mount('corner', 'plain', 'widget', false));
        assert.deepEqual(await read(), coral, 'a corner chat leaves the app alone');

        await page.evaluate((light) => document.body.classList.toggle('light-mode', !light), mode === 'light');
        await page.waitForFunction((want) => document.body.style.getPropertyValue('--bg-elev') === want, fill[mode === 'light' ? 'dark' : 'light']);

        await open();
        assert.notEqual(await page.evaluate(() => window.first), '', 'a reload starts in the last colours');
        await page.evaluate((p) => window.mount('stage', 'plain', p, false), profile);
        assert.equal((await read()).sidebar, fill[mode], 'and a hidden chat that opens no session does not reset them');
        await page.evaluate(() => { document.getElementById('stage').dataset.chatMount = ''; });
        await page.evaluate((p) => window.mount('stage', 'plain', p), profile);
        assert.equal((await read()).page, plain.page, 'back to the default agent, back to the app colours');

        // With motion allowed the change sweeps in from the chat on a desktop and is instant on a phone.
        await page.emulateMedia({ reducedMotion: 'no-preference' });
        await page.evaluate((p) => window.mount('stage', 'coral', p), profile);
        if (name === 'desktop') {
          await page.waitForFunction(() => document.getAnimations().some((item) => item.effect.pseudoElement === '::view-transition-new(root)'
            && parseFloat(getComputedStyle(document.documentElement, '::view-transition-new(root)').getPropertyValue('--wave-radius')) > 0));
        } else assert.equal(await page.evaluate(() => 'colourWave' in document.documentElement.dataset), false);
        await page.waitForFunction(() => !('colourWave' in document.documentElement.dataset));
        assert.equal((await read()).sidebar, fill[mode], 'the new colours stay once the wave has passed');
        assert.deepEqual(errors, []);
      } finally {
        await browser?.close();
        await new Promise((resolve) => server.close(resolve));
      }
    });
  }
}
