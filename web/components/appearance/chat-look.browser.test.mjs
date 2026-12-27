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

const PANELS = `<!doctype html><meta charset="utf-8"><link rel="stylesheet" href="/web/shell/tokens.css">
<link rel="stylesheet" href="/web/components/confirm-dialog/confirm-dialog.css"><link rel="stylesheet" href="/web/components/button/button.css">
<link rel="stylesheet" href="/web/components/config-controls/config-controls.css"><link rel="stylesheet" href="/web/components/tooltip/tooltip.css">
<body class="light-mode" style="margin:0"><div id="app" style="padding:20px"></div><div id="chat" style="padding:20px;margin-top:160px"></div>`;

test('a panel takes the look of what opened it, whatever was pressed last', async () => {
  const server = createServer(async (request, response) => {
    const file = new URL(request.url, 'http://x').pathname;
    if (file === '/') return response.writeHead(200, {'content-type': 'text/html'}).end(PANELS);
    try {
      const body = await readFile(path.join(WEB, file.replace(/^\/web\//, '')));
      response.writeHead(200, {'content-type': file.endsWith('.css') ? 'text/css' : 'text/javascript'}).end(body);
    } catch { response.writeHead(404).end(); }
  });
  await new Promise(resolve => server.listen(0, '127.0.0.1', resolve));
  const {chromium} = await import(process.env.PLAYWRIGHT_MODULE || 'playwright');
  const browser = await chromium.launch({headless: true, executablePath: process.env.CHROMIUM_PATH, args: ['--no-sandbox']});
  try {
    for (const width of [1280, 390]) {
      const page = await browser.newPage({viewport: {width, height: 800}});
      const errors = [];
      page.on('pageerror', error => errors.push(String(error)));
      await page.goto(`http://127.0.0.1:${server.address().port}/`);
      await page.evaluate(async () => {
        const [{applyChatLook}, {openPopover}, {confirmDialog}, {createSelect}, {tipBadge}] = await Promise.all([
          import('/web/components/appearance/chat-look.js'), import('/web/components/popover/popover.js'),
          import('/web/components/confirm-dialog/confirm-dialog.js'), import('/web/components/config-controls/config-controls.js'),
          import('/web/components/tooltip/tooltip.js')]);
        window.look = color => applyChatLook(document.querySelector('#chat'), color && {misc: {color: {light: color, dark: color}, tone: {shift: 0}}});
        window.look('#17241d');
        for (const id of ['app', 'chat']) {
          const host = document.getElementById(id);
          const button = (name, run) => { const node = Object.assign(document.createElement('button'), {textContent: name, className: name}); node.onclick = () => run(node); host.append(node); };
          button('menu', node => {
            const inner = Object.assign(document.createElement('button'), {textContent: 'ask', className: 'ask'});
            inner.onclick = () => void confirmDialog({title: 'Sure?', from: inner});
            openPopover({anchor: node, content: inner, placement: 'below'});
          });
          button('ask-directly', node => void confirmDialog({title: 'Sure?', from: node}));
          const select = createSelect({label: 'Size', value: 'a', options: [['a', 'A'], ['b', 'B']]});
          host.append(select.element, tipBadge('Help'));
        }
      });
      const colour = selector => page.$eval(selector, node => getComputedStyle(node).backgroundColor);
      const chatColour = 'rgb(23, 36, 29)';
      const same = async (selector, chat, what) => {
        await page.waitForSelector(selector);
        const seen = await colour(selector);
        assert.equal(seen === chatColour, chat, `${what} at ${width}: ${seen}`);
      };
      for (const id of ['chat', 'app', 'chat']) {
        const chat = id === 'chat';
        await page.click(`#${id} .menu`);
        await same('.popover', chat, id + ' popover');
        await page.click('.popover .ask');
        await same('dialog', chat, id + ' dialog opened from its popover');
        await page.keyboard.press('Escape');
        await page.waitForSelector('dialog', {state: 'detached'});
        await page.keyboard.press('Escape');
        await page.waitForSelector('.popover', {state: 'detached'});
        await page.click(`#${id} .ask-directly`);
        await same('dialog', chat, id + ' dialog');
        await page.keyboard.press('Escape');
        await page.waitForSelector('dialog', {state: 'detached'});
        await page.click(`#${id} .ctl-select`);
        await same('.ctl-select-panel', chat, id + ' dropdown list');
        await page.keyboard.press('Escape');
        await page.waitForSelector('.ctl-select-panel', {state: 'detached'});
        await page.click(`#${id} .ac-field-tip`);
        await same('.ac-tip-pop', chat, id + ' help bubble');
        await page.keyboard.press('Escape');
      }
      // The last thing pressed is in the chat; a dialog nobody named an opener for stays the app's.
      await page.evaluate(async () => { const {confirmDialog} = await import('/web/components/confirm-dialog/confirm-dialog.js'); void confirmDialog({title: 'App question'}); });
      await same('dialog', false, 'an app dialog after a press in the chat');
      await page.keyboard.press('Escape');
      // An open panel follows a changed look, and a cleared one.
      await page.click('#chat .menu');
      await page.evaluate(() => window.look('#402010'));
      assert.equal(await colour('.popover'), 'rgb(64, 32, 16)', 'an open panel follows the new colour');
      await page.evaluate(() => window.look(null));
      assert.notEqual(await colour('.popover'), 'rgb(64, 32, 16)', 'an open panel follows a cleared look');
      // The app's notification area takes a mounted chat's look, not a sample's.
      const notices = await page.evaluate(() => {
        const area = Object.assign(document.createElement('div'), {id: 'app-notifications'});
        document.body.append(area);
        const host = document.querySelector('#chat');
        window.look('#17241d');
        const sample = area.dataset.apLook ?? null;
        host.dataset.chatMount = 'app';
        window.look('#17241d');
        return {sample, chat: area.dataset.apLook === host.dataset.apLook, fill: area.style.getPropertyValue('--ap-misc-fill')};
      });
      assert.deepEqual(notices, {sample: null, chat: true, fill: '#17241d'});
      assert.deepEqual(errors, []);
      await page.close();
    }
  } finally { await browser.close(); server.close(); }
});
