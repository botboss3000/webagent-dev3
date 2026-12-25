// A dark panel colour in the light theme: labels and hints inside the chat's cards take the panel's own ink.
import test from 'node:test';
import assert from 'node:assert/strict';
import {createServer} from 'node:http';
import {readFile} from 'node:fs/promises';
import path from 'node:path';
import {fileURLToPath} from 'node:url';

const WEB = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '../..');
const PAGE = `<!doctype html><meta charset="utf-8"><link rel="stylesheet" href="/web/shell/tokens.css">
<link rel="stylesheet" href="/web/chat/header/header.css"><link rel="stylesheet" href="/web/embed/embed.css">
<body class="light-mode"><div id="chat" class="chat-surface">
<div class="chat-action"><b style="color:var(--fg-1)">Notes</b><small style="color:var(--fg-3)">Hint</small></div>
<div class="chat-activity-bar" style="color:var(--fg-3)">Working</div></div>
<div id="narrow" style="display:flex;width:60px"><span class="chat-agent-avatar"><i style="width:36px"></i></span><span style="flex:none;width:50px"></span></div>
<div class="chat-panel-head"><div class="chat-head-row"><button class="chat-window-minimize">-</button><button class="chat-window-close">x</button></div></div>`;

test('cards follow a dark panel colour in the light theme and the avatar keeps its width', async () => {
  const server = createServer(async (request, response) => {
    const file = new URL(request.url, 'http://x').pathname;
    if (file === '/') return response.writeHead(200, {'content-type': 'text/html'}).end(PAGE);
    try {
      const body = await readFile(path.join(WEB, file.replace(/^\/web\//, '')));
      response.writeHead(200, {'content-type': file.endsWith('.css') ? 'text/css' : 'text/javascript'}).end(body);
    } catch { response.writeHead(404).end(); }
  });
  await new Promise(resolve => server.listen(0, '127.0.0.1', resolve));
  const {chromium} = await import(process.env.PLAYWRIGHT_MODULE || 'playwright');
  const browser = await chromium.launch({headless: true, executablePath: process.env.CHROMIUM_PATH, args: ['--no-sandbox']});
  try {
    const page = await browser.newPage();
    await page.goto(`http://127.0.0.1:${server.address().port}/`);
    const seen = await page.evaluate(async () => {
      const {applyChatLook} = await import('/web/components/appearance/chat-look.js');
      const brightness = selector => {
        const canvas = Object.assign(document.createElement('canvas'), {width: 1, height: 1}).getContext('2d');
        canvas.fillStyle = getComputedStyle(document.querySelector(selector)).color;
        canvas.fillRect(0, 0, 1, 1);
        return Math.max(...canvas.getImageData(0, 0, 1, 1).data.slice(0, 3));
      };
      const all = () => ['.chat-action b', '.chat-action small', '.chat-activity-bar'].map(brightness);
      const before = all();
      const host = document.querySelector('#chat');
      applyChatLook(host, {misc: {color: {light: '#17241d', dark: '#17241d'}}});
      const dark = all();
      applyChatLook(host, null);
      return {before, dark, after: all(), avatar: document.querySelector('.chat-agent-avatar').getBoundingClientRect().width};
    });
    assert.ok(seen.before.every(value => value < 140), 'the app shows dark text: ' + seen.before);
    assert.ok(seen.dark.every(value => value > 120), 'text on the dark card is light: ' + seen.dark);
    assert.ok(seen.dark[0] > 240, 'labels take the full ink');
    assert.deepEqual(seen.after, seen.before, 'without a panel colour the app look stays');
    assert.equal(seen.avatar, 36, 'a narrow header shortens the name, never the avatar');
    // A phone shows one way back to the button: Close, or Minimize where Close is only the side panel's.
    const shown = () => page.evaluate(() => ['minimize', 'close'].filter(name => document.querySelector('.chat-window-' + name).offsetWidth));
    assert.deepEqual(await shown(), ['minimize', 'close']);
    await page.setViewportSize({width: 358, height: 640});
    assert.deepEqual(await shown(), ['close']);
    await page.evaluate(() => { document.documentElement.dataset.panelClose = ''; });
    assert.deepEqual(await shown(), ['minimize']);
  } finally { await browser.close(); server.close(); }
});
