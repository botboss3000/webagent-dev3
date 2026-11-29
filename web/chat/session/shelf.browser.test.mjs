// The session shelf's New session (+) button: it lists the agents this account can use and starts
// a session with the chosen one through `startAgent`; a host with a fixed agent (the embed
// widget) keeps starting a session for that agent directly. Runs the real shelf module and the
// shared Popover against a static server, at phone and desktop width in both themes.

import http from 'node:http';
import fs from 'node:fs/promises';
import path from 'node:path';
import assert from 'node:assert/strict';
const { chromium } = await import(process.env.PLAYWRIGHT_MODULE || 'playwright');
const root = path.resolve(new URL('../../..', import.meta.url).pathname);
const TYPES = { '.css': 'text/css; charset=utf-8', '.js': 'text/javascript; charset=utf-8', '.mjs': 'text/javascript; charset=utf-8' };
const server = http.createServer(async (req, res) => {
  try {
    const url = new URL(req.url, 'http://localhost');
    if (url.pathname === '/') {
      res.setHeader('content-type', 'text/html');
      res.end('<!doctype html><meta name="viewport" content="width=device-width,initial-scale=1"><link rel="stylesheet" href="/web/shell/tokens.css"><link rel="stylesheet" href="/web/chat/session/shelf.css"><button id="trigger" type="button">Sessions</button>');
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
let browser;
try {
  browser = await chromium.launch({ headless: true, executablePath: process.env.CHROMIUM_PATH, args: ['--no-sandbox'] });
  for (const touch of [false, true]) for (const light of [false, true]) {
    const context = await browser.newContext({ hasTouch: touch, isMobile: touch, viewport: touch ? { width: 390, height: 844 } : { width: 1280, height: 900 } });
    const page = await context.newPage();
    page.setDefaultTimeout(6000);
    const errors = [];
    page.on('pageerror', (error) => { errors.push(error.message); console.error('pageerror: ' + error.message); });
    await page.goto('http://127.0.0.1:' + server.address().port + '/');
    await page.evaluate(async (light) => {
      document.body.classList.toggle('light-mode', light);
      const { openShelf } = await import('/web/chat/session/shelf.js');
      window.calls = [];
      window.started = null;
      window.selected = null;
      window.request = async (url, method = 'GET', body) => {
        calls.push({ url, method, body });
        if (url === '/sessions?status=active') return { sessions: [{ id: 's1', agent_id: 'shared_default', title: 'First session', last_active_at: 20 }], flags: [] };
        if (url === '/sessions') return { id: 'new-' + body.agent_id, agent_id: body.agent_id, title: 'New chat' };
        throw Error('Unscoped route ' + url);
      };
      window.agents = async () => ({ agents: [{ id: 'shared_default', name: 'WebAgent', description: 'Default agent' }, { id: 'agent-b', name: 'Beta' }] });
      window.openIt = (withAgents = true) => openShelf({
        agentId: 'shared_default',
        current: 's1',
        trigger: document.getElementById('trigger'),
        request: window.request,
        agents: withAgents ? window.agents : null,
        startAgent: withAgents ? async (agent, item) => { window.started = { agent, item }; } : null,
        select: (item) => { window.selected = item; },
      });
      window.openIt();
    }, light);
    const newButton = () => page.getByRole('button', { name: 'New session', exact: true });
    await newButton().click();
    await page.waitForSelector('.popover .chat-shelf-agent');
    assert.equal(await page.locator('.chat-shelf-agent').count(), 2, 'every agent this account can use is listed');
    assert.equal(await newButton().evaluate((el) => getComputedStyle(el).webkitTapHighlightColor), 'rgba(0, 0, 0, 0)', 'the button carries no tap highlight');
    assert.equal(await page.locator('.chat-shelf-agent[aria-current="true"] .chat-shelf-agent-name').innerText(), 'WebAgent', 'the open agent is marked');
    assert.equal(await page.locator('.chat-shelf-agent').nth(1).innerText(), 'Beta', 'an agent without a description keeps one line');
    // The popover stays inside the viewport at phone width.
    const box = await page.locator('.popover').boundingBox();
    assert.ok(box.x >= 0 && box.y >= 0 && box.x + box.width <= (touch ? 390 : 1280) + 1 && box.y + box.height <= (touch ? 844 : 900) + 1, 'the agent popover stays on screen ' + JSON.stringify(box));
    // Escape closes the list but leaves the shelf open, and the button reopens it.
    await page.keyboard.press('Escape');
    await page.waitForSelector('.popover', { state: 'detached' });
    assert.equal(await page.locator('.chat-shelf').count(), 1, 'the shelf stays open');
    await newButton().click();
    await page.waitForSelector('.chat-shelf-agent');
    // Choosing an agent starts its session and closes the shelf.
    await page.locator('.chat-shelf-agent', { hasText: 'Beta' }).click();
    await page.waitForFunction(() => window.started !== null);
    assert.deepEqual(await page.evaluate(() => window.started), { agent: 'agent-b', item: { id: 'new-agent-b', agent_id: 'agent-b', title: 'New chat' } });
    const post = (await page.evaluate(() => window.calls)).find((call) => call.method === 'POST');
    assert.equal(post.body.agent_id, 'agent-b', 'the session belongs to the chosen agent');
    assert.equal(await page.locator('.chat-shelf').count(), 0, 'the shelf closes after starting');
    await page.waitForSelector('.popover', { state: 'detached' });
    // A fixed-agent host (the widget) still starts a session directly.
    await page.evaluate(() => window.openIt(false));
    await newButton().click();
    await page.waitForFunction(() => window.selected !== null);
    assert.deepEqual(await page.evaluate(() => window.selected), { id: 'new-shared_default', agent_id: 'shared_default', title: 'New chat' });
    assert.equal(await page.locator('.popover').count(), 0, 'no agent list for a single-agent host');
    assert.equal(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth), true, 'no horizontal overflow');
    assert.deepEqual(errors, []);
    await context.close();
  }
  console.log('PASS session shelf agent picker: lists every usable agent, marks the open one, Escape closes the list only, the chosen agent starts its own session, a fixed agent still starts directly, no overflow');
} finally {
  await browser?.close();
  server.close();
}
