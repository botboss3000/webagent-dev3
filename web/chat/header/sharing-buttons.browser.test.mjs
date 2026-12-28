// Browser fixture: the header's Share, Request help and People buttons in a real chat mount against a stand-in
// server, at phone and desktop width. It proves that they sit in the second row on the right, show
// only for what GET /sessions/{sid}/sharing says and take no space otherwise, carry the unread count,
// open their panel, that the three keep one row, and that a chat with
// its own requests loads them only when it says it has sharing.
import test from 'node:test';
import assert from 'node:assert/strict';
import { createServer } from 'node:http';
import { readFile } from 'node:fs/promises';
import { fileURLToPath } from 'node:url';
import path from 'node:path';

const ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..', '..', '..');
const TYPES = { '.css': 'text/css', '.js': 'text/javascript; charset=utf-8', '.mjs': 'text/javascript; charset=utf-8', '.json': 'application/json', '.html': 'text/html; charset=utf-8' };
const SHOTS = process.env.SHOTS || '';
// The app's files as far as this fixture needs them (the UI-test container has no config/).
const plain = { left: [], center: [], right: [] };
const elev = { style: 'flat', fill: 'elev', border: 'hairline', elevation: 4 };
const header = (left) => ({ controls: { ...(left.length ? { default: { space_px: 16, space_px_coarse: 11 } } : {}), sidebar: { surface: elev }, 'session-title': { surface: elev }, share: {}, 'request-help': {}, people: {} },
  rows: [{ ...plain, left, right: ['session-title'] }, { ...plain, right: ['share', 'request-help', 'people'] }, plain] });
const CONFIG = {
  'chat-shell': () => ({ surface: { style: 'plain' }, widths: {} }),
  'chat-header': (profile) => header(profile === 'mobile' ? ['sidebar'] : []),
  'chat-footer': () => ({ surface: elev, controls: {}, idle: { rows: { 1: { left: [], center: ['input'], right: ['send'] } } } }),
  'chat-messages': () => ({ padding_top_px: 72, user: { surface: { style: 'plain', fill: 'tint' } }, agent: { surface: { style: 'plain' } }, kinds: {}, gutters: {} }),
};
const PAGE = `<!doctype html><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1">
${['shell/tokens', 'components/button/button', 'chat/chat', 'chat/header/header', 'chat/controls/session-title/session-title', 'components/shelf/shelf',
  'chat/session/shelf', 'chat/controls/session-dropdown/row', 'chat/composer/composer', 'chat/controls/input/input', 'components/control-box/control-box']
  .map((name) => `<link rel="stylesheet" href="/web/${name}.css">`).join('')}
<body style="margin:0;background:var(--bg-0);color:var(--fg-1);font-family:sans-serif"><div id="chat-panel" style="height:100vh;display:flex;flex-direction:column;position:relative"></div>
<script type="module">import { mountChat } from '/web/chat/chat.js'; window.mountChat = mountChat; window.ready = true;</script>`;
const OWNER = { can_send: true, can_control: true, can_invite: true };

async function withPage(phone, run) {
  const sharing = {};
  const requests = [];
  const messages = [{ id: 'm1', seq: 1, role: 'user', content: 'Can you check the order?', created_at: 1 }, { id: 'm2', seq: 2, role: 'assistant', content: 'It ships on Monday. '.repeat(30), created_at: 2 }];
  const api = (url) => {
    const session = url.pathname.match(/^\/api\/v3\/sessions\/(\w+)(\/\w+)?$/);
    if (url.pathname === '/api/v3/auth/me') return { user_id: 'u1', is_admin: false, csrf_token: 'x' };
    if (url.pathname === '/api/v3/models/agents') return { agents: [{ id: 'a', name: 'Fixture' }] };
    if (session?.[2] === '/sharing') return sharing[session[1]] || {};
    if (session && !session[2]) return { session: { id: session[1], agent_id: 'a', title: 'Order 1042', history_revision: 1 }, messages, first_seq: 1, last_seq: 2, runs: [], components: [] };
    if (url.pathname.startsWith('/api/v3/sessions')) return { sessions: [], flags: {}, total: 0 };
    return {};
  };
  const server = createServer(async (request, response) => {
    const url = new URL(request.url, 'http://127.0.0.1');
    requests.push(url.pathname);
    const json = (body) => { response.writeHead(200, { 'content-type': 'application/json' }); response.end(JSON.stringify(body)); };
    if (url.pathname === '/') { response.writeHead(200, { 'content-type': TYPES['.html'] }); return response.end(PAGE); }
    if (url.pathname.endsWith('/events') || url.pathname.endsWith('/stream')) { response.writeHead(200, { 'content-type': 'text/event-stream' }); return response.write(': open\n\n'); }
    if (url.pathname.startsWith('/api/')) return json(api(url));
    if (url.pathname === '/config/ui/vibrate.json') return json({ enabled: false, duration_ms: 0 });
    if (url.pathname === '/config/web/styles.json') return json({ styles: { flat: { elevation: 0 } } });
    if (url.pathname.startsWith('/config/')) return json(CONFIG[path.basename(url.pathname, '.json')]?.(url.searchParams.get('profile')) || {});
    try {
      const file = path.join(ROOT, path.normalize(url.pathname));
      if (!file.startsWith(path.join(ROOT, 'web'))) throw new Error('outside');
      const bytes = await readFile(file);
      response.writeHead(200, { 'content-type': TYPES[path.extname(file)] || 'application/octet-stream' });
      return response.end(bytes);
    } catch { response.writeHead(404); return response.end('{}'); }
  });
  await new Promise((resolve) => server.listen(0, '127.0.0.1', resolve));
  let browser = null;
  try {
    const { chromium } = await import(process.env.PLAYWRIGHT_MODULE || 'playwright');
    browser = await chromium.launch({ headless: true, executablePath: process.env.CHROMIUM_PATH, args: ['--no-sandbox'] });
    const context = await browser.newContext(phone ? { viewport: { width: 360, height: 740 }, hasTouch: true, isMobile: true } : { viewport: { width: 1200, height: 800 } });
    const page = await context.newPage();
    page.setDefaultTimeout(8000);
    const errors = [];
    page.on('pageerror', (error) => errors.push(error.message));
    await page.goto(`http://127.0.0.1:${server.address().port}/`);
    await page.waitForFunction(() => window.ready === true);
    await run({ page, sharing, requests });
    assert.deepEqual(errors, []);
  } finally {
    await browser?.close();
    server.closeAllConnections();
    await new Promise((resolve) => server.close(resolve));
  }
}

const mount = (page, name, session) => page.evaluate(async ({ name, session }) => {
  const host = document.querySelector('#chat-panel');
  if (host.dataset.chatMount) return host.openSession({ id: session, agent_id: 'a' });
  await window.mountChat(host, name, 'a', null, { id: session, agent_id: 'a', title: 'Order 1042' });
  await host.chatAttaching;
}, { name, session });

for (const [name, phone] of [['desktop', false], ['mobile', true]]) {
  test(`${name}: Share and People appear only when the chat has a use for them`, async () => {
    await withPage(phone, async ({ page, sharing, requests }) => {
      const share = page.getByRole('button', { name: 'Share this chat' });
      const people = page.getByRole('button', { name: /^People in this chat/ });
      const help = page.locator('[data-chat-control="request-help"]');
      const row = page.locator('[data-chat-head-row="1"]');
      const height = async () => (await page.locator('.chat-head-grid').boundingBox()).height;
      const read = async () => page.evaluate(() => document.querySelector('#chat-panel').chatPeople.refresh());
      const shot = async (label) => { if (SHOTS) await page.screenshot({ path: `${SHOTS}/${name}-${label}.png` }); };

      // An agent that does not share: neither button, and no room for them.
      sharing.s1 = { access: { ...OWNER, can_invite: false }, policy: {}, people: { revision: 0, last_seq: 0, unread: 0, shown: false } };
      await mount(page, name, 's1');
      await page.waitForFunction(() => document.querySelector('#chat-panel').chatPeople?.data);
      assert.equal(await row.isVisible(), false);
      const one = await height();
      assert.equal(one, (await page.locator('[data-chat-head-row="0"]').boundingBox()).height, 'the header is its first row alone');
      await shot('hidden');

      // The owner of a chat nobody joined: Share alone, second row, right.
      sharing.s1 = { access: OWNER, policy: { shareable: true, help: true }, invitations: [], people: { revision: 1, last_seq: 0, unread: 0, shown: false } };
      await read();
      await share.waitFor();
      assert.equal(await people.isVisible(), false);
      const box = await share.boundingBox();
      const edge = await page.locator('.chat-panel-head').boundingBox();
      assert.ok(box.y >= (await page.locator('[data-chat-head-row="0"]').boundingBox()).y + 34, 'under the first row');
      assert.ok(edge.x + edge.width - (box.x + box.width) <= 12, 'at the right edge');
      assert.ok(box.width >= (phone ? 44 : 34) && box.height >= (phone ? 44 : 34));
      assert.ok(await height() > one);

      // Shared, with unread messages: both, the count drawn and spoken.
      sharing.s1 = { ...sharing.s1, people: { revision: 2, last_seq: 9, unread: 3, shown: true } };
      await read();
      await people.waitFor();
      assert.ok((await people.boundingBox()).x > box.x - 60 && (await people.boundingBox()).y === (await share.boundingBox()).y);
      assert.equal(await people.getAttribute('aria-label'), 'People in this chat, 3 unread');
      assert.equal(await page.locator('.chat-people-badge').textContent(), '3');
      await shot('shared');
      await page.evaluate(() => document.body.classList.toggle('light-mode'));
      sharing.s1.people = { ...sharing.s1.people, unread: 120 };
      await read();
      assert.equal(await page.locator('.chat-people-badge').textContent(), '99+');
      assert.equal(await people.getAttribute('aria-label'), 'People in this chat, 120 unread');
      const badge = await page.locator('.chat-people-badge').boundingBox();
      assert.ok(badge.x + badge.width <= edge.x + edge.width + 1, 'the count stays inside the chat');
      await shot('shared-light');

      // A press opens the panel; the button says so.
      const panel = page.getByRole('dialog', { name: 'Share this chat' });
      await (phone ? share.tap() : share.click());
      await panel.waitFor();
      assert.equal(await share.getAttribute('aria-expanded'), 'true');
      await shot('panel');
      await panel.getByRole('button', { name: 'Close' }).click();
      assert.equal(await share.getAttribute('aria-expanded'), 'false');
      assert.equal(await share.evaluate((button) => document.activeElement === button), true);
      await people.focus();
      await page.keyboard.press('Enter');
      const others = page.getByRole('dialog', { name: 'People' });
      await others.waitFor();
      assert.equal(await people.getAttribute('aria-expanded'), 'true');
      await others.getByRole('button', { name: 'Close' }).click();
      assert.equal(await people.evaluate((button) => document.activeElement === button), true);
      await others.waitFor({ state: 'detached' });

      // Request help between them, in the same row at every width: icon alone on a phone, with its
      // words on a wide screen, and the words follow the request.
      assert.equal(await help.isVisible(), false, 'nobody to ask');
      for (const [status, can_ask, words] of [['none', true, 'Request help'], ['pending', false, 'Help asked'], ['taken', false, 'Staff joined']]) {
        sharing.s1 = { ...sharing.s1, staff: { can_ask }, help: { status } };
        await read();
        await help.waitFor();
        assert.equal(await help.getAttribute('aria-label'), words);
        assert.equal(await help.locator('.chat-request-help-label').isVisible(), !phone);
        for (const width of phone ? [360, 390] : [1200]) {
          await page.setViewportSize({ width, height: 800 });
          const boxes = await Promise.all([share, help, people].map((button) => button.boundingBox()));
          assert.equal(new Set(boxes.map((item) => item.y + item.height / 2)).size, 1, `one row at ${width}`);
          assert.ok(boxes[0].x + boxes[0].width <= boxes[1].x && boxes[1].x + boxes[1].width <= boxes[2].x && boxes[2].x + boxes[2].width <= width, `in order at ${width}`);
          for (const item of boxes) assert.ok(item.width >= (phone ? 44 : 34) && item.height >= (phone ? 44 : 34));
        }
        await shot(`help-${status}`);
      }
      sharing.s1.help = { status: 'closed' };
      await read();
      assert.equal(await help.isVisible(), false);

      // Another chat, joined by a link: People without Share. Then its access ends.
      sharing.s2 = { access: { ...OWNER, can_control: false, can_invite: false }, policy: {}, people: { revision: 1, last_seq: 0, unread: 0, shown: false } };
      await mount(page, name, 's2');
      await people.waitFor();
      assert.equal(await share.isVisible(), false);
      sharing.s2 = {};
      await read();
      assert.equal(await row.isVisible(), false, 'missing fields hide all three');
      assert.ok(requests.some((item) => item.endsWith('/controls/share/share.js')));
    });
  });

  test(`${name}: a chat with its own requests has the buttons only with sharing`, async () => {
    await withPage(phone, async ({ page, requests }) => {
      const open = (sharing) => page.evaluate(async ({ profile, sharing }) => {
        const host = document.querySelector('#chat-panel');
        host.dataset.chatMount = '';
        await window.mountChat(host, profile, 'a',
          { connect: false, sharing, request: async () => ({}), createStream: () => ({ close() {} }), me: {} });
      }, { profile: name === 'desktop' ? 'widget' : name, sharing });
      await open(false);
      assert.equal(await page.locator('.chat-session-title').count(), 1);
      assert.equal(await page.locator('[data-chat-control="share"], [data-chat-control="request-help"], [data-chat-control="people"]').count(), 0);
      assert.equal(requests.some((item) => /controls\/(share|request-help|people)\//.test(item)), false);
      await open(true);
      assert.deepEqual(await page.locator('[data-chat-head-row="1"] [data-chat-control]').evaluateAll((items) => items.map((item) => item.dataset.chatControl)), ['share', 'request-help', 'people']);
      assert.equal(await page.locator('[data-chat-head-row="1"]').isVisible(), false, 'no room taken before the server says what the chat may do');
    });
  });
}
