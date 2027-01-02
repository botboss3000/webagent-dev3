// The notification service worker (web/push/worker.js), run in a small sandbox: what a push
// shows, and where a tap goes. Plain node; no browser needed.
import { test } from 'node:test';
import {brand} from '../shared-assets/brand/brand.js';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import vm from 'node:vm';

const SOURCE = fs.readFileSync(new URL('./worker.js', import.meta.url), 'utf8');
const ORIGIN = 'https://app.example';

/** A fresh worker with recording fakes: `shown` notifications, `windows`, `opened`, `cache`. */
function worker({ windows = [], shown = [] } = {}) {
  const handlers = {};
  const world = { shown: [], closed: [], opened: [], posted: [], focused: [], cache: new Map(), windows };
  const registration = {
    async getNotifications(filter = {}) {
      return shown.filter((n) => !filter.tag || n.tag === filter.tag)
        .map((n) => ({ ...n, close: () => world.closed.push(n.tag) }));
    },
    async showNotification(title, options) { world.shown.push({ title, ...options }); },
  };
  const clients = {
    async matchAll() { return world.windows; },
    async openWindow(url) { world.opened.push(url); },
    async claim() {},
  };
  const caches = {
    async open() {
      return { async put(key, response) { world.cache.set(key, JSON.parse(await response.text())); } };
    },
  };
  const self = {
    registration, clients, location: { origin: ORIGIN },
    addEventListener: (name, handler) => { handlers[name] = handler; },
    skipWaiting() {},
    crypto,
  };
  world.scope = vm.createContext({ self, caches, Response, URL, Date, JSON, console });
  vm.runInContext(SOURCE, world.scope);
  /** Fire `name` with `event`; resolves when the worker's waitUntil work is done. */
  world.fire = async (name, event) => {
    let work = Promise.resolve();
    handlers[name]({ ...event, waitUntil: (promise) => { work = promise; } });
    await work;
  };
  world.push = (message) => world.fire('push', { data: message === undefined ? null : { json: () => {
    if (message instanceof Error) throw message;
    return message;
  } } });
  world.tap = (data) => world.fire('notificationclick', { notification: { data, close() {} } });
  return world;
}

/** An app window as clients.matchAll returns it. */
function appWindow(path, { refuse = false, nested = false } = {}) {
  const window = {
    url: ORIGIN + path, frameType: nested ? 'nested' : 'top-level', posted: [], focused: 0,
    async focus() {
      if (refuse) throw Error('focus refused');
      window.focused += 1;
      return window;
    },
    postMessage(message) { window.posted.push(message); },
  };
  return window;
}

test('a push shows its title, text, tag, icons and the chat to open', async () => {
  const w = worker();
  await w.push({ web_push: 8030, notification: { title: 'Trip', body: 'Needs your approval: Send email.', tag: 'chat-1' },
    event: 'e1', chat: 'abc-123', closed: [], v: 1 });
  assert.equal(w.shown.length, 1);
  const [shown] = w.shown;
  assert.equal(shown.title, 'Trip');
  assert.equal(shown.body, 'Needs your approval: Send email.');
  assert.equal(shown.tag, 'chat-1');
  assert.equal(shown.icon, '/web/shared-assets/brand/icon-192.png');
  assert.equal(shown.badge, '/web/push/badge-96.png');
  assert.equal(shown.silent, false);
  assert.deepEqual({ ...shown.data }, { event: 'e1', chat: 'abc-123', page: '' });
});

test('a push that cannot be read still shows something', async () => {
  for (const message of [undefined, new SyntaxError('not JSON'), 'text', { notification: {} }]) {
    const w = worker();
    await w.push(message);
    assert.equal(w.shown.length, 1, String(message));
    assert.equal(w.shown[0].title, brand.name);
    assert.equal(w.shown[0].body, 'A chat has news for you');
    assert.equal(w.shown[0].tag, 'webagent');
  }
});

test('the same event again comes without sound, and closed places close first', async () => {
  const w = worker({ shown: [{ tag: 'chat-1', data: { event: 'e1' } }, { tag: 'chat-2', data: {} }] });
  await w.push({ notification: { title: 'Trip', body: 'Again', tag: 'chat-1' }, event: 'e1', closed: ['chat-2', 7, ''] });
  assert.deepEqual(w.closed, ['chat-2']);
  assert.equal(w.shown[0].silent, true);
  const other = worker({ shown: [{ tag: 'chat-1', data: { event: 'e0' } }] });
  await other.push({ notification: { title: 'Trip', tag: 'chat-1' }, event: 'e1' });
  assert.equal(other.shown[0].silent, false, 'a new event in the same place sounds');
  const quiet = worker();
  await quiet.push({ notification: { title: 'Trip', silent: true }, event: 'e1' });
  assert.equal(quiet.shown[0].silent, true);
});

test('only the title and text come from the message, cut to the server limits', async () => {
  const w = worker();
  // 81 characters, the 80th an emoji (two UTF-16 units): cut after the emoji, never inside it.
  const title = '\u00e9'.repeat(79) + '\u{1F600}' + 'x';
  await w.push({ notification: { title, body: 'b'.repeat(159) + '\u{1F600}\u{1F600}', tag: 'chat-1',
    icon: 'https://elsewhere.example/i.png', badge: 'https://elsewhere.example/b.png', image: 'https://elsewhere.example/x.png',
    actions: [{ action: 'approve', title: 'Approve' }], requireInteraction: true }, event: 'e1' });
  const [shown] = w.shown;
  assert.equal(shown.title, '\u00e9'.repeat(79) + '\u{1F600}');
  assert.equal(shown.body, 'b'.repeat(159) + '\u{1F600}');
  assert.equal(shown.icon, '/web/shared-assets/brand/icon-192.png');
  assert.equal(shown.badge, '/web/push/badge-96.png');
  assert.deepEqual(Object.keys(shown).sort(), ['badge', 'body', 'data', 'icon', 'renotify', 'silent', 'tag', 'title']);
});

test('a chat id that is not one is dropped', async () => {
  for (const chat of ['../admin', 'a'.repeat(65), 'a b', 7]) {
    const w = worker();
    await w.push({ notification: { title: 'Trip' }, event: 'e1', chat });
    assert.equal(w.shown[0].data.chat, '', String(chat));
  }
});

test('a tap brings the newest app window forward and tells it the chat', async () => {
  const embedded = appWindow('/app?embed_auth=1');
  const elsewhere = appWindow('/web/landing');
  const nested = appWindow('/app', { nested: true });
  const app = appWindow('/app?session_id=old');
  const w = worker({ windows: [embedded, elsewhere, nested, app] });
  await w.tap({ event: 'e1', chat: 'abc-123' });
  assert.equal(app.focused, 1);
  // A copy: objects made in the sandbox have its own prototypes.
  assert.deepEqual(app.posted.map((message) => ({ ...message })), [{ namespace: 'webagent.push', chat: 'abc-123', page: '' }]);
  for (const other of [embedded, elsewhere, nested]) assert.equal(other.focused + other.posted.length, 0);
  assert.equal(w.opened.length, 0);
  assert.equal(w.cache.get('/web/push/opened').chat, 'abc-123', 'the page also finds the chat in the cache');
});

test('a tap opens a new window at the chat when there is none, or focus is refused', async () => {
  const none = worker();
  await none.tap({ event: 'e1', chat: 'abc-123' });
  assert.deepEqual(none.opened, ['/app?session_id=abc-123&from=push']);
  const refused = worker({ windows: [appWindow('/app', { refuse: true })] });
  await refused.tap({ event: 'e1', chat: 'abc-123' });
  assert.deepEqual(refused.opened, ['/app?session_id=abc-123&from=push']);
  const plain = worker();
  await plain.tap({ event: 'e1', chat: '../admin' });
  assert.deepEqual(plain.opened, ['/app?from=push'], 'a bad chat id opens the app, not the id');
  assert.equal(plain.cache.size, 0);
});

test('a message about a conversation opens its page, and no other page', async () => {
  const w = worker();
  await w.push({ notification: { title: 'News' }, event: 'e1', page: '/admin/messages/c-1' });
  assert.equal(w.shown[0].data.page, '/admin/messages/c-1');
  await w.tap({ event: 'e1', chat: '', page: '/notifications/c-1' });
  assert.deepEqual(w.opened, ['/app?from=push#/notifications/c-1']);
  assert.equal(w.cache.get('/web/push/opened').page, '/notifications/c-1');
  for (const page of ['/admin/users', '/notifications/../x', '//elsewhere.example', '/notifications/', 7]) {
    const other = worker();
    await other.push({ notification: { title: 'News' }, event: 'e1', page });
    assert.equal(other.shown[0].data.page, '', String(page));
    await other.tap({ event: 'e1', page });
    assert.deepEqual(other.opened, ['/app?from=push']);
  }
});

/** A worker whose fetch answers from `replies` ({status, body}) and keeps what it was sent. */
function pressing(replies) {
  const w = worker();
  w.sent = [];
  w.scope.fetch = async (url, options) => {
    w.sent.push({ url, ...options, body: options.body && JSON.parse(options.body) });
    const { status = 200, body = {} } = replies.shift() || {};
    return new Response(JSON.stringify(body), { status });
  };
  w.press = (action, notification) => w.fire('notificationclick', { action, notification: { title: 'Trip', tag: 't', close() {}, ...notification } });
  return w;
}
const SIGNED_IN = { body: { csrf_token: 'c' } };

test('buttons come by name, at most two, and carry what they answer', async () => {
  const w = worker();
  const show = async (message) => { await w.push({ notification: { title: 'Trip' }, event: 'e1', chat: 'c-1', ...message }); return w.shown.at(-1); };
  const titles = (shown) => shown.actions.map((one) => one.title);
  const approval = await show({ buttons: ['approve', 'deny', 'later'], approval: 'ap-1' });
  assert.deepEqual([...titles(approval)], ['Approve', 'Deny']);
  assert.equal(approval.data.approval, 'ap-1');
  const choice = await show({ buttons: ['choice'], choice: { panel: 'p1', revision: 2, options: [{ id: 'o1', label: 'Dana' }, { id: 'o2', label: 'Priya' }] } });
  assert.deepEqual([...titles(choice)], ['Dana', 'Priya']);
  for (const buttons of ['approve', ['toString', 'delete', 7], ['choice']]) assert.equal((await show({ buttons })).actions, undefined, String(buttons));
});

test('Approve, a choice and the reminder are sent with the browser\'s own sign-in', async () => {
  const w = pressing([SIGNED_IN, {}, {}, SIGNED_IN, {}, { status: 500 }, SIGNED_IN, {}]);
  const data = { event: 'e1', chat: 'c-1', page: '', approval: 'ap-1', choice: { panel: 'p1', revision: 2, options: ['o1', 'o2'] } };
  for (const action of ['approve', 'choice:1', 'later']) await w.press(action, { data });
  const [approve, read, choose, readToo, later] = w.sent.filter((one) => one.method === 'POST');
  assert.equal(approve.url, '/api/v3/approvals/ap-1/decision');
  assert.equal(approve.headers['x-csrf-token'], 'c');
  assert.deepEqual([approve.body.decision, approve.body.from, typeof approve.body.client_request_id], ['approve', 'phone', 'string']);
  // Answered here, so its entry is read; whether that worked changes nothing for the person.
  for (const one of [read, readToo]) assert.deepEqual([one.url, one.body], ['/api/v3/notifications/agents/read', { event: 'e1' }]);
  assert.equal(choose.url, '/api/v3/sessions/c-1/components/p1/answer');
  assert.deepEqual([choose.body.answer, choose.body.revision], [{ option_id: 'o2' }, 2]);
  assert.deepEqual([later.url, later.body], ['/api/v3/notifications/agents/later', { event: 'e1', minutes: 60 }]);
  assert.equal(w.shown.length + w.opened.length, 0);
});

test('"Try again" is an ordinary message in the chat, and marks its entry read', async () => {
  const w = pressing([SIGNED_IN, {}, {}]);
  await w.press('retry', { data: { event: 'e1', chat: 'c-1', page: '' } });
  const [said, read] = w.sent.filter((one) => one.method === 'POST');
  assert.equal(said.url, '/api/v3/sessions/c-1/messages');
  assert.deepEqual([said.body.text, typeof said.body.client_message_id], ['Try again', 'string']);
  assert.equal(read.body.event, 'e1');
  assert.equal(w.opened.length, 0);
});

test('a refused answer comes back saying why, and is not sent again', async () => {
  const data = { event: 'e1', chat: 'c-1', page: '', approval: 'ap-1' };
  const refused = pressing([SIGNED_IN, { status: 403, body: { error: 'Open the app to approve this' } }]);
  await refused.press('approve', { data });
  assert.match(refused.shown[0].body, /did not work: Open the app to approve this/);
  assert.deepEqual([refused.shown[0].tag, refused.shown[0].data.chat, refused.shown[0].actions], ['t', 'c-1', undefined]);
  const signedOut = pressing([{ body: {} }]);
  await signedOut.press('deny', { data });
  assert.equal(signedOut.sent.length, 1);
  assert.match(signedOut.shown[0].body, /Sign in/);
});

test('the other buttons open the chat or their own page', async () => {
  for (const [action, address] of [['review', '/app?session_id=c-1&from=push'], ['limits', '/app?session_id=c-1&from=push#/plans'], ['all', '/app?session_id=c-1&from=push#/notifications']]) {
    const w = pressing([]);
    await w.press(action, { data: { event: 'e1', chat: 'c-1', page: '' } });
    assert.deepEqual([w.opened, w.sent.length], [[address], 0]);
  }
});

test('the Components page shows the words of these buttons', () => {
  const demo = fs.readFileSync(new URL('../admin/pages/components/notifications-demo.js', import.meta.url), 'utf8');
  const named = [...demo.matchAll(/ buttons: \[('[^\]]*')\]/g)].flatMap(([, list]) => list.split(', ').map((word) => word.slice(1, -1)));
  assert.ok(named.length > 10, 'the buttons of the samples are found');
  assert.deepEqual(named.filter((word) => !SOURCE.includes(`'${word}'`)), []);
});
