// A real chat mount against a stand-in server for one chat with others in it: the Share, Request help
// and People panels, what the chat says about staff and the names on messages are tested on it. `server` holds what the server knows and is
// changed by the page's own requests; `fail[path end]` makes the next such request
// answer that status, or `[status, body]`. A test with a page of its own (web/embed) passes `open`, which shows
// the chat in its way, and `api`, whose answers `[status, body]` come before this server's.
import { createServer } from 'node:http';
import { readFile } from 'node:fs/promises';
import { fileURLToPath } from 'node:url';
import path from 'node:path';

const ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..', '..', '..', '..');
const TYPES = { '.css': 'text/css', '.js': 'text/javascript; charset=utf-8', '.mjs': 'text/javascript; charset=utf-8', '.json': 'application/json', '.html': 'text/html; charset=utf-8' };
const plain = { left: [], center: [], right: [] };
const elev = { style: 'flat', fill: 'elev', border: 'hairline', elevation: 4 };
export const CONFIG = {
  'chat-shell': { surface: { style: 'plain' }, widths: {} },
  'chat-header': { controls: { 'session-title': { surface: elev }, share: {}, 'request-help': {}, people: {} }, rows: [{ ...plain, right: ['session-title'] }, { ...plain, right: ['share', 'request-help', 'people'] }, plain] },
  'chat-footer': { surface: elev, controls: { input: { placeholder: 'Send a message', enter_behavior: 'auto' } }, idle: { rows: { 1: { left: [], center: ['input'], right: ['send'] } } } },
  'chat-messages': { padding_top_px: 110, padding_bottom_px: 16, user: { surface: { style: 'plain', fill: 'tint' }, tail: true }, agent: { surface: { style: 'plain' } }, kinds: {}, gutters: {} },
};
const SHEETS = ['shell/tokens', 'shell/shell', 'components/list/list', 'components/config-controls/config-controls', 'components/button/button', 'components/confirm-dialog/confirm-dialog', 'chat/chat',
  'chat/header/header', 'chat/controls/session-title/session-title', 'components/shelf/shelf', 'chat/session/shelf', 'chat/controls/session-dropdown/row', 'chat/composer/composer', 'chat/composer-above', 'chat/panels/panels', 'chat/controls/input/input', 'components/control-box/control-box'];
const PAGE = `<!doctype html><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1">
${SHEETS.map((name) => `<link rel="stylesheet" href="/web/${name}.css">`).join('')}
<body style="margin:0;background:var(--bg-0);color:var(--fg-1);font-family:sans-serif"><div id="chat-panel" style="position:fixed;inset:0;width:100%;display:flex;flex-direction:column"></div>
<script src="/web/vendor/marked.min.js"></script><script src="/web/vendor/purify.min.js"></script>
<script type="module">import { mountChat } from '/web/chat/chat.js'; import { answerBack, consumeBack } from '/web/shell/history-back.js';
addEventListener('popstate', () => consumeBack()); answerBack(); window.mountChat = mountChat; window.ready = true;</script>`;

export const OWNER = { user_id: 'ann', display_name: 'Ann', role: 'owner', guest: false, joined_at: 1, you: true };
export const access = (over = {}) => ({ can_send: true, can_control: true, can_invite: true, can_leave: false, can_remove: true, can_give_whole_history: true, ...over });
/** What `/sharing` says about the agent's team; at first the owner can ask and staff may join. */
export const staff = (over = {}) => ({ available: true, may_join: false, closed: false, private: false, can_ask: true, may_open: true, can_close: true, open_days: 7, ...over });

/** What the stand-in server holds at first: Ann's chat, nobody else in it. */
export const start = (over = {}) => ({
  user: 'ann',
  messages: [{ id: 'm1', seq: 1, role: 'user', author_id: 'ann', content: 'Can you check the order?', created_at: 1766740000 }, { id: 'm2', seq: 2, role: 'assistant', content: 'It ships on Monday.', created_at: 1766740100 }],
  sharing: { policy: { shareable: true, help: true }, help: { status: 'none' }, access: access(), people: { revision: 1, last_seq: 0, unread: 0, joined_can_invite: false, shown: false },
    history_from: false, links: { group_default: 10, group_max: 50 }, participants: [OWNER], invitations: [] },
  people: [],
  gone: false,
  ...over,
});

/** Runs `run({page, server, calls, fail, notify, shot, base, press})` on a phone (touch, 360x740 or another `width`) or a computer (1200x800). */
export async function withChat({ phone, width = 360, reducedMotion = 'no-preference', light = false, state = {}, share = false, api = () => null, open = null }, run) {
  const server = start(state);
  const calls = [];
  const fail = {};
  const streams = new Set();
  const mine = () => server.sharing.participants.find((person) => person.you) || {};
  const count = () => { server.sharing.people = { ...server.sharing.people, last_seq: server.people.at(-1)?.seq || 0 }; };
  const route = (method, url, body) => {
    const at = url.pathname.replace('/api/v3', '');
    for (const [end, status] of Object.entries(fail)) if (`${method} ${at}`.endsWith(end)) { delete fail[end]; return Array.isArray(status) ? status : [status, { error: 'Refused' }]; }
    const own = api({ method, at, body, server, url });
    if (own) return own;
    if (at === '/auth/me') return [200, { user_id: server.user, is_admin: false, csrf_token: 'x' }];
    if (at === '/models/agents') return [200, { agents: [{ id: 'a', name: 'Fixture' }] }];
    // Another chat, closed to this reader until they join it: `server.other` is `{ id, offer, refuse }`.
    const other = server.other && new RegExp(`^/sessions/${server.other.id}(/.*)?$`).exec(at);
    if (other && other[1] === '/join' && method === 'POST' && server.other.refuse) return server.other.refuse;
    if (other && other[1] === '/join' && server.other.offer) { if (method === 'POST') server.other.joined = true; return [200, method === 'POST' ? { joined: true, already: false } : server.other.offer]; }
    if (other && !server.other.joined) return [404, { error: 'Session not found' }];
    if (other) return [200, other[1] ? {} : { session: { id: server.other.id, agent_id: 'a', title: 'Refund', history_revision: 1 }, messages: [{ id: 'o1', seq: 1, role: 'user', content: 'Where is my refund?', created_at: 1766740000 }], first_seq: 1, last_seq: 1, history_revision: 1, runs: [], components: [] }];
    const tail = /^\/sessions\/s1(\/.*)?$/.exec(at)?.[1];
    if (tail === undefined && at !== '/sessions/s1') return [200, at.startsWith('/sessions') ? { sessions: [], flags: [], total: 0 } : {}];
    if (server.gone) return [404, { error: 'Session not found' }];
    const sharing = server.sharing;
    if (!tail) return [200, { session: { id: 's1', agent_id: 'a', title: 'Order 1042', history_revision: 1 }, messages: server.messages, first_seq: 1, last_seq: server.messages.at(-1).seq, history_revision: 1, runs: server.runs || [], components: [], access: { can_send: true, can_control: true, can_manage_queue: true } }];
    if (tail === '/sharing') { count(); return [200, sharing]; }
    if (method === 'POST' && tail === '/invitations') {
      const link = { id: `link-${sharing.invitations.length + 1}`, mine: true, made_by_name: 'Ann', max_joins: body.max_joins, joins: 0, whole_history: body.whole_history, created_at: 1, expires_at: Math.floor(Date.now() / 1000) + body.expires_in, state: 'open' };
      sharing.invitations = [link, ...sharing.invitations];
      return [200, { id: link.id, token: `made-${link.id}`, expires_at: link.expires_at, max_joins: link.max_joins, whole_history: link.whole_history }];
    }
    const invitation = /^\/invitations\/([^/]+)(\/link)?$/.exec(tail);
    if (tail === '/help' && method === 'POST') {
      if ((sharing.staff.private || sharing.staff.closed) && body.open !== true) return [409, { error: 'Refused', code: 'needs_consent' }];
      sharing.staff = { ...sharing.staff, closed: false };
      sharing.help = { id: 'h1', status: 'pending', requested_by: server.user, requested_at: 1766745000, opened_private: sharing.staff.private, taken_by: null, taken_at: null };
      return [200, { help: sharing.help }];
    }
    if (tail === '/help/answer' || tail === '/help') {
      if (body.request_id !== sharing.help.id) return [409, { error: 'Refused', code: 'changed' }];
      const status = method === 'POST' ? (body.allow ? 'pending' : 'cancelled') : sharing.help.status === 'taken' ? 'closed' : 'cancelled';
      sharing.help = { ...sharing.help, status, requested_at: 1766745000 };
      return [200, { help: sharing.help }];
    }
    if (invitation?.[2]) return [200, { token: `again-${invitation[1]}` }];
    if (invitation && method === 'DELETE') { sharing.invitations = sharing.invitations.map((link) => (link.id === invitation[1] ? { ...link, state: 'off' } : link)); return [200, {}]; }
    if (tail === '/people-invite') { sharing.people = { ...sharing.people, joined_can_invite: body.allowed, revision: sharing.people.revision + 1 }; return [200, { allowed: body.allowed, revision: sharing.people.revision }]; }
    if (tail === '/people-messages' && method === 'GET') {
      const limit = Number(url.searchParams.get('limit') || 50);
      const [after, before] = ['after', 'before'].map((name) => (url.searchParams.has(name) ? Number(url.searchParams.get(name)) : null));
      const rows = after !== null ? server.people.filter((row) => row.seq > after).slice(0, limit) : server.people.filter((row) => before === null || row.seq < before).slice(-limit);
      return [200, { messages: rows, first_seq: server.people[0]?.seq || 0, last_seq: server.people.at(-1)?.seq || 0, unread: sharing.people.unread }];
    }
    if (tail === '/people-messages') {
      const row = { seq: (server.people.at(-1)?.seq || 0) + 1, id: body.client_message_id, author_id: server.user, author_name: mine().display_name, guest: mine().guest === true, kind: 'message', text: body.text, created_at: 1766750000 };
      server.people.push(row);
      return [200, row];
    }
    if (tail === '/people-messages/read') { sharing.people = { ...sharing.people, unread: 0 }; return [200, { unread: 0 }]; }
    if (method === 'DELETE' && tail.startsWith('/people/')) {
      const user = decodeURIComponent(tail.slice(8));
      if (user === server.user) server.gone = true;
      sharing.participants = sharing.participants.filter((person) => person.user_id !== user);
      return [200, { removed: true }];
    }
    return [200, {}];
  };
  const http = createServer(async (request, response) => {
    const url = new URL(request.url, 'http://127.0.0.1');
    // The widget's loader runs on another website.
    response.setHeader('access-control-allow-origin', '*');
    const json = (status, body) => { response.writeHead(status, { 'content-type': 'application/json' }); response.end(JSON.stringify(body)); };
    if (url.pathname === '/' || url.pathname === '/app') { response.writeHead(200, { 'content-type': TYPES['.html'] }); return response.end(PAGE); }
    if (url.pathname.endsWith('/events')) { response.writeHead(200, { 'content-type': 'text/event-stream' }); streams.add(response); return response.write(': open\n\n'); }
    if (url.pathname.startsWith('/api/')) {
      let text = '';
      for await (const chunk of request) text += chunk;
      const body = text ? JSON.parse(text) : undefined;
      calls.push({ method: request.method, path: url.pathname.replace('/api/v3', ''), query: url.search, body });
      return json(...route(request.method, url, body));
    }
    if (url.pathname === '/config/ui/vibrate.json') return json(200, { enabled: false, duration_ms: 0 });
    if (url.pathname === '/config/web/styles.json') return json(200, { styles: { flat: { elevation: 0 } } });
    if (url.pathname.startsWith('/config/')) return json(200, CONFIG[path.basename(url.pathname, '.json')] || {});
    try {
      const file = path.join(ROOT, path.normalize(url.pathname === '/embed/a' ? '/web/embed/embed.html' : url.pathname));
      if (!file.startsWith(path.join(ROOT, 'web'))) throw new Error('outside');
      const bytes = await readFile(file);
      response.writeHead(200, { 'content-type': TYPES[path.extname(file)] || 'application/octet-stream' });
      return response.end(bytes);
    } catch { response.writeHead(404); return response.end('{}'); }
  });
  await new Promise((resolve) => http.listen(0, '127.0.0.1', resolve));
  const base = `http://127.0.0.1:${http.address().port}`;
  let browser = null;
  try {
    const { chromium } = await import(process.env.PLAYWRIGHT_MODULE || 'playwright');
    browser = await chromium.launch({ headless: true, executablePath: process.env.CHROMIUM_PATH, args: ['--no-sandbox'] });
    const context = await browser.newContext({ reducedMotion, ...(phone ? { viewport: { width, height: 740 }, hasTouch: true, isMobile: true } : { viewport: { width: 1200, height: 800 } }), permissions: ['clipboard-read', 'clipboard-write'] });
    const page = await context.newPage();
    page.setDefaultTimeout(8000);
    const errors = [];
    page.on('pageerror', (error) => errors.push(error.message));
    await page.addInitScript((given) => {
      window.sent = [];
      navigator.canShare = () => given;
      if (given) navigator.share = async (data) => { window.sent.push(data.url); };
    }, share);
    if (!open) {
      await page.goto(base + '/app');
      await page.waitForFunction(() => window.ready === true);
    }
    const theme = (name) => page.evaluate((on) => document.body.classList.toggle('light-mode', on), name === 'light');
    await theme(light ? 'light' : 'dark');
    if (open) await open({ page, context, base });
    else await page.evaluate(async (name) => {
      const host = document.querySelector('#chat-panel');
      await window.mountChat(host, name, 'a', null, { id: 's1', agent_id: 'a', title: 'Order 1042' });
      await host.chatAttaching;
    }, phone ? 'mobile' : 'desktop');
    if (!open) await page.waitForFunction(() => document.querySelector('#chat-panel').chatPeople?.data);
    /** Tells the page over the stream that the chat's people or taken-back messages changed, as the server does. */
    const notify = (withdrawn = null) => { count(); for (const stream of streams) stream.write(`event: session_updated\ndata: ${JSON.stringify({ session: { id: 's1', history_revision: 1 }, people: server.sharing.people, withdrawn, help: { id: server.sharing.help.id, status: server.sharing.help.status } })}\n\n`); };
    /** Pictures in both themes when SHOTS names a folder, taken once the panel has slid in. */
    const shot = async (label) => {
      if (!process.env.SHOTS) return;
      await page.waitForTimeout(300);
      for (const name of ['dark', 'light']) { await theme(name); await page.waitForTimeout(60); await page.screenshot({ path: `${process.env.SHOTS}/${label}-${phone ? 'phone' : 'desktop'}-${name}.png` }); }
      await theme(light ? 'light' : 'dark');
    };
    const press = (target) => (phone ? target.tap() : target.click());
    await run({ page, server, calls, fail, notify, shot, base, press });
    if (errors.length) throw new Error('page errors: ' + errors.join('; '));
  } finally {
    await browser?.close();
    http.closeAllConnections();
    await new Promise((resolve) => http.close(resolve));
  }
}

/** What in `selector` is wider than the page. */
export const overflows = (page, selector) => page.evaluate((name) => [...document.querySelectorAll(name + ', ' + name + ' *')].filter((item) => item.getClientRects().length && item.getBoundingClientRect().right > innerWidth + 1).map((item) => item.className), selector);
