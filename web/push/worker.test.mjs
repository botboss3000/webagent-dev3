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
  };
  vm.runInNewContext(SOURCE, { self, caches, Response, URL, Date, JSON, console });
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
