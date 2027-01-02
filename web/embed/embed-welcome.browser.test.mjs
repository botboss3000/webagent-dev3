// Browser fixture (#606): the website widget shows the owner's welcome text to a new visitor, before any
// guest account or chat exists, together with the guest line and the starters above the message box.
import test from 'node:test';
import assert from 'node:assert/strict';
import { createServer } from 'node:http';
import { readFile } from 'node:fs/promises';
import { fileURLToPath } from 'node:url';
import path from 'node:path';

const ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..', '..');
const TYPES = { '.html': 'text/html; charset=utf-8', '.css': 'text/css', '.js': 'text/javascript; charset=utf-8', '.json': 'application/json', '.svg': 'image/svg+xml' };
const DESCRIPTOR = { agent: { id: 'agent-a', name: 'Shop helper' }, web_chat: {}, widget: {}, config: {}, visitors: true,
  welcome: { text: 'Welcome to our shop.', starters: ['What are your prices?'] }, guest_notice: { keep_days: 30, archive_days: 0 } };

for (const [width, height] of [[390, 844], [1440, 900]]) {
  test(`the widget shows the welcome text to a new visitor (#606, ${width}px)`, async () => {
    const writes = [];
    let refuseChat = false;
    const server = createServer(async (request, response) => {
      const url = new URL(request.url, 'http://127.0.0.1');
      const json = (status, value) => { response.writeHead(status, { 'content-type': 'application/json' }); response.end(JSON.stringify(value)); };
      if (url.pathname.startsWith('/api/')) {
        if (request.method !== 'GET') writes.push(url.pathname);
        if (url.pathname.endsWith('/descriptor')) return json(200, DESCRIPTOR);
        if (url.pathname.endsWith('/access-mode')) return json(200, { guest_access: true });
        if (url.pathname.endsWith('/challenge')) return json(200, { challenge_id: 'c1', expires_at: Date.now() / 1000 + 300 });
        return json(404, {});
      }
      if (url.pathname === '/web/chat/chat.html' && refuseChat) { response.writeHead(503); return response.end(); }
      const name = url.pathname === '/embed/agent-a' ? '/web/embed/embed.html' : url.pathname;
      try {
        const file = path.join(ROOT, path.normalize(name));
        if (!file.startsWith(ROOT + path.sep + 'web' + path.sep)) throw new Error('outside');
        const bytes = await readFile(file);
        response.writeHead(200, { 'content-type': TYPES[path.extname(file)] || 'application/octet-stream' });
        response.end(bytes);
      } catch { json(404, {}); }
    });
    await new Promise((resolve) => server.listen(0, '127.0.0.1', resolve));
    const origin = `http://127.0.0.1:${server.address().port}`;
    let browser = null;
    try {
      const { chromium } = await import(process.env.PLAYWRIGHT_MODULE || 'playwright');
      browser = await chromium.launch({ headless: true, executablePath: process.env.CHROMIUM_PATH, args: ['--no-sandbox'] });
      const page = await browser.newPage({ viewport: { width, height } });
      // A chat page that could not load leaves its box with Try again and no script error (#997).
      const errors = [];
      page.on('pageerror', (error) => errors.push(error.message));
      refuseChat = true;
      await page.goto(`${origin}/embed/agent-a?origin=${encodeURIComponent(origin)}`);
      const again = page.locator('#chat-panel .chat-unavailable').getByRole('button', { name: 'Try again' });
      await again.waitFor();
      await page.waitForTimeout(300);
      assert.deepEqual(errors, []);
      refuseChat = false;
      await again.click();
      await page.locator('.wa-starter').waitFor({ timeout: 20000 });
      await page.waitForFunction(() => document.querySelector('.wa-suggestions')?.classList.contains('carousel'));
      const suggestions = await page.evaluate(() => {
        const strip = document.querySelector('.wa-suggestions'), host = strip.parentElement;
        return { host: host.classList.contains('carousel-host'), buttons: host.querySelectorAll('.carousel-chevron').length,
          inside: [...host.querySelectorAll('.carousel-chevron')].some((button) => strip.contains(button)) };
      });
      assert.deepEqual(suggestions, { host: true, buttons: 2, inside: false }, 'widget suggestions use the shared carousel');
      // The website's loader sends this when its visitor opens the widget.
      await page.evaluate(() => { document.getElementById('chat-panel').dataset.embedVisible = 'true'; });
      const card = page.locator('.chat-welcome');
      assert.equal(await card.innerText(), 'Welcome to our shop.');
      const box = await card.boundingBox();
      const line = await page.locator('.chat-transcript-status').boundingBox();
      const composer = await page.locator('#composer').boundingBox();
      assert.ok(box && box.y >= 0 && box.x >= 0 && box.x + box.width <= width, `welcome on screen: ${JSON.stringify(box)}`);
      assert.ok(line && line.y >= box.y + box.height && line.y + line.height <= composer.y, `guest line between welcome and message box: ${JSON.stringify({ box, line, composer })}`);
      assert.equal(await page.locator('.chat-welcome-starter').count(), 0, 'the starters stay in the suggestion row');
      assert.deepEqual(writes, [], 'no guest or chat is created');
      if (process.env.SHOT) await page.screenshot({ path: `${process.env.SHOT}/widget-${width}.png` });
      // /login and /signup show a card without a password field; its button opens the popup.
      for (const [typed, title, button, popup] of [['/login me words', 'Sign in to Shop helper', 'Sign in', 'connect'], ['/signup', 'Create an account for Shop helper', 'Create account', 'signup']]) {
        await page.fill('.composer-input', typed);
        await page.click('.composer-btn-send');
        const sign = page.locator('#chat-action-panel [data-sign-in-card]');
        await sign.waitFor();
        assert.equal(await sign.locator('.chat-action-heading').innerText(), title);
        assert.equal(await sign.locator('input').count(), 0, 'no password is typed on the website');
        assert.equal(await sign.locator('.chat-action-actions').evaluate((row) => row.parentElement.classList.contains('carousel-host')), true, 'the card buttons sit in the shared carousel');
        assert.deepEqual(await sign.locator('.chat-action-action').allTextContents(), ['Dismiss', 'Continue as guest', button]);
        const at = await sign.boundingBox();
        assert.ok(at.x >= 0 && at.x + at.width <= width && at.y >= 0, `on screen: ${JSON.stringify(at)}`);
        assert.equal(await page.inputValue('.composer-input'), '');
        if (process.env.SHOT) await page.screenshot({ path: `${process.env.SHOT}/widget${popup}-${width}.png` });
        const [opened] = await Promise.all([page.waitForEvent('popup'), sign.getByRole('button', { name: button }).click()]);
        await opened.waitForURL(`**/app?embed_auth=${popup}`);
        assert.equal(await sign.count(), 0);
        await opened.close();
        await page.getByText('Sign-in ended').waitFor();
      }
      assert.ok(writes.every((path) => path.endsWith('/challenge')), 'no guest or chat is created: ' + writes);
    } finally {
      await browser?.close();
      await new Promise((resolve) => server.close(resolve));
    }
  });
}

test('the header on a website shows the description the server gives', async () => {
  const header = { rows: [{ left: ['agent-details'], center: [], right: [] }], controls: { 'agent-details': { avatar: true, name: true, description: true } } };
  const server = createServer(async (request, response) => {
    const url = new URL(request.url, 'http://127.0.0.1');
    const json = (status, value) => { response.writeHead(status, { 'content-type': 'application/json' }); response.end(JSON.stringify(value)); };
    if (url.pathname.endsWith('/descriptor')) return json(200, { ...DESCRIPTOR, agent: { ...DESCRIPTOR.agent, description: 'Answers about orders.' }, web_chat: { 'chat-header.json': header } });
    if (url.pathname.endsWith('/access-mode')) return json(200, { guest_access: true });
    if (url.pathname.startsWith('/api/')) return json(404, {});
    try {
      const file = path.join(ROOT, path.normalize(url.pathname === '/embed/agent-a' ? '/web/embed/embed.html' : url.pathname));
      if (!file.startsWith(ROOT + path.sep + 'web' + path.sep)) throw new Error('outside');
      const bytes = await readFile(file);
      response.writeHead(200, { 'content-type': TYPES[path.extname(file)] || 'application/octet-stream' });
      response.end(bytes);
    } catch { json(404, {}); }
  });
  await new Promise((resolve) => server.listen(0, '127.0.0.1', resolve));
  const origin = `http://127.0.0.1:${server.address().port}`;
  let browser = null;
  try {
    const { chromium } = await import(process.env.PLAYWRIGHT_MODULE || 'playwright');
    browser = await chromium.launch({ headless: true, executablePath: process.env.CHROMIUM_PATH, args: ['--no-sandbox'] });
    const page = await browser.newPage({ viewport: { width: 390, height: 844 } });
    await page.goto(`${origin}/embed/agent-a?origin=${encodeURIComponent(origin)}`);
    await page.locator('.chat-agent-details').waitFor({ timeout: 20000 });
    assert.equal(await page.locator('.chat-agent-details .chat-agent-name-text').textContent(), 'Shop helper');
    assert.equal(await page.locator('.chat-agent-details .chat-agent-name-sub').textContent(), 'Answers about orders.');
  } finally {
    await browser?.close();
    await new Promise((resolve) => server.close(resolve));
  }
});

test('a visitor whose first message is refused reads why once, until Dismiss (#604)', async () => {
  const reason = "This agent can't reply right now. Contact the administrator.";
  const server = createServer(async (request, response) => {
    const url = new URL(request.url, 'http://127.0.0.1');
    const json = (status, value) => { response.writeHead(status, { 'content-type': 'application/json' }); response.end(JSON.stringify(value)); };
    const at = url.pathname.replace('/api/v3', '');
    if (url.pathname.startsWith('/api/')) {
      if (at.endsWith('/descriptor')) return json(200, DESCRIPTOR);
      if (at.endsWith('/access-mode')) return json(200, { guest_access: true });
      if (at.endsWith('/guest')) return json(200, { token: 'fixture', expires_at: Date.now() / 1000 + 3600, user: { user_id: 'guest', is_guest: true } });
      if (at === '/sessions' && request.method === 'POST') return json(200, { id: 's1', agent_id: 'agent-a' });
      if (at === '/sessions') return json(200, { sessions: [] });
      if (at === '/sessions/s1/messages' && request.method === 'POST') return json(409, { error: reason });
      if (at === '/sessions/s1') return json(200, { session: { id: 's1', agent_id: 'agent-a' }, messages: [], runs: [], last_seq: 0, access: { can_send: true, can_control: true, can_manage_queue: true } });
      return json(404, {});
    }
    try {
      const file = path.join(ROOT, path.normalize(url.pathname === '/embed/agent-a' ? '/web/embed/embed.html' : url.pathname));
      if (!file.startsWith(ROOT + path.sep + 'web' + path.sep)) throw new Error('outside');
      const bytes = await readFile(file);
      response.writeHead(200, { 'content-type': TYPES[path.extname(file)] || 'application/octet-stream' });
      response.end(bytes);
    } catch { json(404, {}); }
  });
  await new Promise((resolve) => server.listen(0, '127.0.0.1', resolve));
  const origin = `http://127.0.0.1:${server.address().port}`;
  let browser = null;
  try {
    const { chromium } = await import(process.env.PLAYWRIGHT_MODULE || 'playwright');
    browser = await chromium.launch({ headless: true, executablePath: process.env.CHROMIUM_PATH, args: ['--no-sandbox'] });
    const page = await browser.newPage({ viewport: { width: 390, height: 844 } });
    const errors = [];
    page.on('pageerror', (error) => errors.push(error.message));
    await page.goto(`${origin}/embed/agent-a?origin=${encodeURIComponent(origin)}`);
    await page.locator('.wa-starter').waitFor({ timeout: 20000 });
    await page.evaluate(() => { document.getElementById('chat-panel').dataset.embedVisible = 'true'; });
    await page.fill('.composer-input', 'hello');
    await page.click('.composer-btn-send');
    await page.getByRole('alert').waitFor();
    assert.equal(await page.getByText(reason).count(), 1, 'said once');
    assert.equal(await page.locator('#notice').textContent(), '');
    assert.equal(await page.locator('.chat-welcome').isVisible(), true, 'the welcome is back after signing in as a guest');
    assert.equal(await page.inputValue('.composer-input'), 'hello');
    if (process.env.SHOT) await page.screenshot({ path: `${process.env.SHOT}/widget-refused.png` });
    await page.getByRole('alert').getByRole('button', { name: 'Dismiss' }).click();
    assert.equal(await page.getByText(reason).count(), 0);
    assert.deepEqual(errors, []);
  } finally {
    await browser?.close();
    await new Promise((resolve) => server.close(resolve));
  }
});

test('a returning visitor whose saved sign-in cannot be renewed still gets the first message sent, as one guest', async () => {
  const seen = { resume: 0, guest: 0, sent: 0 };
  const later = (ms) => new Promise((resolve) => setTimeout(resolve, ms));
  const server = createServer(async (request, response) => {
    const url = new URL(request.url, 'http://127.0.0.1');
    const json = (status, value) => { response.writeHead(status, { 'content-type': 'application/json' }); response.end(JSON.stringify(value)); };
    const at = url.pathname.replace('/api/v3', '');
    if (url.pathname.startsWith('/api/')) {
      if (at.endsWith('/descriptor')) return json(200, DESCRIPTOR);
      if (at.endsWith('/access-mode')) return json(200, { guest_access: true });
      // The first renewal at opening, and the one a request asks for while the visitor types.
      if (at.endsWith('/resume')) { seen.resume += 1; await later(seen.resume === 1 ? 0 : 400); return json(429, { error: 'Too many requests' }); }
      if (at.endsWith('/guest')) { seen.guest += 1; await later(600); return json(200, { token: 'fixture', expires_at: Date.now() / 1000 + 3600, user: { user_id: 'guest', is_guest: true } }); }
      if (at === '/sessions' && request.method === 'POST') return json(200, { id: 's1', agent_id: 'agent-a' });
      if (at === '/sessions') return json(200, { sessions: [] });
      if (at === '/sessions/s1/messages' && request.method === 'POST') { seen.sent += 1; return json(409, { error: 'Refused' }); }
      if (at === '/sessions/s1') return json(200, { session: { id: 's1', agent_id: 'agent-a' }, messages: [], runs: [], last_seq: 0, access: { can_send: true, can_control: true, can_manage_queue: true } });
      return json(404, {});
    }
    try {
      const file = path.join(ROOT, path.normalize(url.pathname === '/embed/agent-a' ? '/web/embed/embed.html' : url.pathname));
      if (!file.startsWith(ROOT + path.sep + 'web' + path.sep)) throw new Error('outside');
      const bytes = await readFile(file);
      response.writeHead(200, { 'content-type': TYPES[path.extname(file)] || 'application/octet-stream' });
      response.end(bytes);
    } catch { json(404, {}); }
  });
  await new Promise((resolve) => server.listen(0, '127.0.0.1', resolve));
  const origin = `http://127.0.0.1:${server.address().port}`;
  let browser = null;
  try {
    const { chromium } = await import(process.env.PLAYWRIGHT_MODULE || 'playwright');
    browser = await chromium.launch({ headless: true, executablePath: process.env.CHROMIUM_PATH, args: ['--no-sandbox'] });
    const page = await browser.newPage({ viewport: { width: 390, height: 844 } });
    const errors = [];
    page.on('pageerror', (error) => errors.push(error.message));
    await page.addInitScript(() => localStorage.setItem('webagent.widget.resume:agent-a', 'old'));
    await page.goto(`${origin}/embed/agent-a?origin=${encodeURIComponent(origin)}`);
    await page.locator('.wa-starter').waitFor({ timeout: 20000 });
    await page.evaluate(() => { document.getElementById('chat-panel').dataset.embedVisible = 'true'; });
    await page.fill('.composer-input', 'hello');
    await page.click('.composer-btn-send');
    await page.waitForTimeout(100);
    await page.click('.composer-btn-send');
    await page.getByRole('alert').first().waitFor({ timeout: 15000 });
    assert.equal(seen.guest, 1, 'one guest');
    assert.ok(seen.sent >= 1, 'the message was sent');
    assert.deepEqual(errors, []);
  } finally {
    await browser?.close();
    await new Promise((resolve) => server.close(resolve));
  }
});

test('an agent with accounts of its own has its own guest on the website and no sign-in', async () => {
  const asked = [];
  const scopes = { 'agent-a': 'scope-app', 'agent-c': 'scope-client', 'agent-d': 'scope-client' };
  const server = createServer(async (request, response) => {
    const url = new URL(request.url, 'http://127.0.0.1');
    const json = (status, value) => { response.writeHead(status, { 'content-type': 'application/json' }); response.end(JSON.stringify(value)); };
    const at = url.pathname.replace('/api/v3', '');
    if (url.pathname.startsWith('/api/')) {
      let text = '';
      for await (const part of request) text += part;
      const agent = Object.keys(scopes).find((id) => at.includes(`/${id}/`));
      if (at.endsWith('/descriptor')) return json(200, { ...DESCRIPTOR, agent: { id: agent, name: agent }, guest_scope: scopes[agent], guests_only: agent !== 'agent-a' });
      if (at.endsWith('/access-mode')) return json(200, { guest_access: true });
      if (at.endsWith('/guest')) {
        asked.push(`guest ${agent}`);
        return json(200, { token: 'fixture', resume_token: `kept-${agent}`, expires_at: Date.now() / 1000 + 3600, user: { user_id: 'guest', is_guest: true } });
      }
      if (at.endsWith('/resume')) { asked.push(`resume ${agent} ${JSON.parse(text).resume_token}`); return json(401, { error: 'Sign in required' }); }
      if (at === '/sessions' && request.method === 'GET') return json(200, { sessions: [] });
      if (at === '/sessions') return json(200, { id: 's1', agent_id: agent });
      if (at === '/sessions/s1/messages' && request.method === 'POST') return json(409, { error: 'Full' });
      if (at === '/sessions/s1') return json(200, { session: { id: 's1' }, messages: [], runs: [], last_seq: 0, access: { can_send: true, can_control: true, can_manage_queue: true } });
      return json(404, {});
    }
    try {
      const file = path.join(ROOT, path.normalize(url.pathname.startsWith('/embed/agent-') ? '/web/embed/embed.html' : url.pathname));
      if (!file.startsWith(ROOT + path.sep + 'web' + path.sep)) throw new Error('outside');
      const bytes = await readFile(file);
      response.writeHead(200, { 'content-type': TYPES[path.extname(file)] || 'application/octet-stream' });
      response.end(bytes);
    } catch { json(404, {}); }
  });
  await new Promise((resolve) => server.listen(0, '127.0.0.1', resolve));
  const origin = `http://127.0.0.1:${server.address().port}`;
  let browser = null;
  try {
    const { chromium } = await import(process.env.PLAYWRIGHT_MODULE || 'playwright');
    browser = await chromium.launch({ headless: true, executablePath: process.env.CHROMIUM_PATH, args: ['--no-sandbox'] });
    const page = await browser.newPage({ viewport: { width: 390, height: 844 } });
    const open = async (agent) => {
      await page.goto(`${origin}/embed/${agent}?origin=${encodeURIComponent(origin)}`);
      await page.locator('.wa-starter').waitFor({ timeout: 20000 });
      await page.evaluate(() => { document.getElementById('chat-panel').dataset.embedVisible = 'true'; });
    };
    const send = async (text) => { await page.fill('.composer-input', text); await page.click('.composer-btn-send'); };
    await open('agent-a');
    await send('hello');
    await page.getByText('Full').first().waitFor();
    await open('agent-c');
    await send('/login');
    await page.getByText('There is no sign-in here. Send a message to chat as a guest.').waitFor();
    assert.equal(await page.locator('[data-sign-in-card]').count(), 0);
    if (process.env.SHOT) await page.screenshot({ path: `${process.env.SHOT}/widget-guests-only.png` });
    await send('hello');
    await page.getByText('Full').first().waitFor();
    assert.deepEqual(asked, ['guest agent-a', 'guest agent-c'], "the app's guest is not taken along");
    // The next agent with the same accounts asks for the guest the website already has.
    await open('agent-d');
    await send('hello');
    await page.getByText('Full').first().waitFor();
    assert.equal(asked[2], 'resume agent-d kept-agent-c');
  } finally {
    await browser?.close();
    await new Promise((resolve) => server.close(resolve));
  }
});
