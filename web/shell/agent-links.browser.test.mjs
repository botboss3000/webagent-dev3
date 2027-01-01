// The addresses /agent/<name>, /agent/<name>/chat/<id> and /agent/<name>/<page> open the app there, stay in the
// address bar, survive a reload and answer the back button; old conversation links forward, old agent links do not.
import test from 'node:test';
import assert from 'node:assert/strict';
import { createServer } from 'node:http';
import { readFile } from 'node:fs/promises';
import { fileURLToPath } from 'node:url';
import path from 'node:path';

const WEB = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
const { chromium } = await import(process.env.PLAYWRIGHT_MODULE || 'playwright');
const TYPES = { '.html': 'text/html', '.css': 'text/css', '.js': 'text/javascript', '.json': 'application/json', '.svg': 'image/svg+xml' };
const AGENTS = [{ id: 'shared_default', name: 'Alpha', short_name: 'webagent', owned: true, can_manage: true }, { id: 'agent-b', name: 'Beta', short_name: 'basil-ember', owned: true, can_manage: true }];
const CHAT = { id: 'chat-1', agent_id: 'agent-b', title: 'Orders', last_active_at: 5, metadata_revision: 1 };
const OWN = { ...CHAT, id: 'chat-2', agent_id: 'shared_default', last_active_at: 4 };

const server = createServer(async (request, response) => {
  const url = new URL(request.url, 'http://127.0.0.1');
  const json = (status, body) => { response.writeHead(status, { 'content-type': 'application/json', 'cache-control': 'no-store' }); response.end(JSON.stringify(body)); };
  if (url.pathname === '/api/v3/auth/setup-status') return json(200, { initialized: true });
  if (url.pathname === '/api/v3/auth/me') return json(200, { is_admin: false, user_id: 'fixture', role: 'user', csrf_token: 'fixture' });
  if (url.pathname === '/api/v3/models/agents') return json(200, { agents: AGENTS });
  if (url.pathname.startsWith('/api/v3/agent-names/')) {
    const agent = AGENTS.find((item) => item.short_name === url.pathname.split('/').pop());
    return agent ? json(200, { id: agent.id }) : json(404, {});
  }
  if (url.pathname === '/api/v3/sessions/chat-1') return json(200, { session: CHAT, messages: [] });
  if (url.pathname === '/api/v3/sessions/chat-2') return json(200, { session: OWN, messages: [] });
  if (url.pathname === '/api/v3/sessions') return json(200, { sessions: [CHAT, OWN] });
  if (url.pathname.startsWith('/api/') || url.pathname.startsWith('/config/')) return json(404, { error: 'not found' });
  const file = url.pathname === '/app' || url.pathname.startsWith('/agent/') ? path.join(WEB, 'index.html') : path.resolve(WEB, '..', '.' + url.pathname);
  try {
    if (!file.startsWith(WEB + path.sep)) throw Error('outside');
    const body = await readFile(file);
    response.writeHead(200, { 'content-type': TYPES[path.extname(file)] || 'application/octet-stream' });
    response.end(body);
  } catch {
    response.writeHead(404);
    response.end('missing');
  }
});
await new Promise((resolve) => server.listen(0, '127.0.0.1', resolve));
const origin = `http://127.0.0.1:${server.address().port}`;
const browser = await chromium.launch({ headless: true, executablePath: process.env.CHROMIUM_PATH, args: ['--no-sandbox'] });
test.after(async () => { await browser.close(); await new Promise((resolve) => server.close(resolve)); });

for (const [name, width] of [['desktop', 1280], ['phone', 390]]) {
  const phone = width < 800;
  const start = async (t, address) => {
    const context = await browser.newContext({ viewport: { width, height: 844 }, hasTouch: phone, isMobile: phone, reducedMotion: 'reduce' });
    t.after(() => context.close());
    const page = await context.newPage();
    page.setDefaultTimeout(8000);
    page.faults = [];
    page.on('pageerror', (error) => page.faults.push(error.message));
    page.go = async (to) => { await page.goto(origin + to); await page.waitForFunction(() => !document.body.classList.contains('is-booting')); };
    // The part of the address that names the place; ?main= only remembers the page behind a phone's chat.
    // A computer's chat column opens the newest chat, whose id joins the address of any page.
    page.at = (want) => page.waitForFunction((want) => { const url = new URL(location.href); url.searchParams.delete('main'); if (!want.includes('session_id')) url.searchParams.delete('session_id'); return url.pathname + url.search + url.hash === want; }, want)
      .catch(async () => assert.equal(page.url().slice(origin.length), want));
    page.route = () => page.evaluate(() => document.body.dataset.route);
    await page.go(address);
    return page;
  };

  test(`${name}: a settings page opens at its agent's address, and back returns to it`, async (t) => {
    const page = await start(t, '/agent/basil-ember/abilities');
    await page.at('/agent/basil-ember/abilities');
    assert.equal(await page.route(), '/agents/agent-b/abilities');
    await page.waitForFunction(() => document.getElementById('page-title').textContent === 'Beta > Abilities');
    await page.evaluate(() => { location.hash = '#/agents/shared_default/members'; });
    await page.at('/agent/webagent/members');
    await page.evaluate(() => { location.hash = '#/agents/agent-b/members'; });
    await page.at('/agent/basil-ember/members');
    await page.goBack();
    await page.at('/agent/webagent/members');
    assert.equal(await page.route(), '/agents/shared_default/members');
    await page.evaluate(() => { location.hash = '#/wiki'; });
    await page.at('/app#/wiki');
    await page.goBack();
    await page.at('/agent/webagent/members');
    await page.reload();
    await page.at('/agent/webagent/members');
    assert.deepEqual(page.faults, []);
  });

  test(`${name}: an old link to a conversation of the app's own agent shows its address`, async (t) => {
    const page = await start(t, '/app?session_id=chat-2');
    await page.at('/agent/webagent/chat/chat-2');
    assert.equal(await page.route(), phone ? '/chat' : '/sessions');
    await page.reload();
    await page.at('/agent/webagent/chat/chat-2');
    assert.deepEqual(page.faults, []);
  });

  test(`${name}: a conversation opens at its agent's address, also from an old link`, async (t) => {
    const page = await start(t, '/agent/basil-ember/chat/chat-1');
    await page.at('/agent/basil-ember/chat/chat-1');
    await page.waitForFunction(() => document.querySelector('#chat-panel[data-session="chat-1"], .chat-page[data-session="chat-1"]'));
    assert.equal(await page.route(), phone ? '/chat' : '/sessions');
    // Add credit in the chat leads back to it after the payment.
    assert.equal(await page.evaluate(async () => (await import('/web/components/plan-panel/payment.js')).planAddress()), '/app?tab=account&billing=buy&session_id=chat-1');
    await page.go('/app?session_id=chat-1');
    await page.at('/agent/basil-ember/chat/chat-1');
    await page.reload();
    await page.at('/agent/basil-ember/chat/chat-1');
    // The conversation stays in the address beside another page.
    await page.evaluate(() => { location.hash = '#/agents/shared_default/members'; });
    await page.at('/agent/webagent/members?session_id=chat-1');
    assert.deepEqual(page.faults, []);
  });

  test(`${name}: a link followed just as the chat opens is not lost`, async (t) => {
    const page = await start(t, '/agent/webagent/members');
    await page.at('/agent/webagent/members');
    await page.evaluate(() => { location.hash = '#/agents/agent-b/members'; window.dispatchEvent(new Event('v3:chat-address')); });
    await page.at('/agent/basil-ember/members');
    assert.equal(await page.route(), '/agents/agent-b/members');
  });

  test(`${name}: an agent's old addresses no longer open it`, async (t) => {
    const page = await start(t, '/app?tab=agents&agent=agent-b&agentView=abilities');
    assert.equal(await page.route(), '/sessions');
    await page.goto('about:blank');
    await page.go('/app#/chat/basil-ember');
    assert.equal(await page.evaluate(() => window.__webagentChatAgent), undefined);
  });
}

// #935: the chat column takes the address's conversation once; the phone's own chat page then opened the newest one.
test('a window narrowed to a phone keeps the conversation that was open', async (t) => {
  const context = await browser.newContext({ viewport: { width: 1280, height: 844 }, reducedMotion: 'reduce' });
  t.after(() => context.close());
  const page = await context.newPage();
  page.setDefaultTimeout(8000);
  await page.goto(origin + '/app?session_id=chat-2');
  await page.waitForFunction(() => document.querySelector('#chat-panel[data-session="chat-2"]'));
  await page.waitForFunction(() => location.pathname === '/agent/webagent/chat/chat-2');
  await page.setViewportSize({ width: 390, height: 844 });
  await page.evaluate(() => { if (document.body.dataset.route !== '/chat') location.hash = '#/chat'; });
  await page.waitForFunction(() => document.querySelector('.chat-page[data-session]'));
  assert.equal(await page.evaluate(() => document.querySelector('.chat-page').dataset.session), 'chat-2');
});
