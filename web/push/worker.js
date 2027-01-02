'use strict';
// The service worker for notifications on this device (docs/push-notifications-implementation.md, "In the
// browser"). It is registered with the narrow scope /web/push/, so it controls no page, needs no
// extra header and cannot change how the app loads: no imports, no fetch handler, one fixed
// address without a version stamp (web/push/device.js registers it again at every opening, which
// picks up a changed copy).
//
// push: always show something, even when the text cannot be read; Safari withdraws the
//   permission from a site whose push shows nothing. A repeat of the event already shown under
//   the same tag comes without sound; the places named in `closed` are closed first. Only the
//   title and text come from the message, cut to the server's own limits; icons are fixed.
// Buttons (`buttons`, at most two; an iPhone shows none): the message names them, the words and what
//   each may do are fixed here (BUTTONS). Approve, Deny, a choice, "Try again" and the reminder are
//   sent from here with the browser's own sign-in; when that fails the notification comes back and says so.
//   Every other button opens the chat or a page. The server decides what may be approved here.
// notificationclick: remember the chat, or the page, for the app (Cache Storage, read by device.js when the
//   app becomes visible), bring the newest app window forward and tell it which chat to open
//   without waiting for an answer (a tab in the background is often frozen); only when there is
//   no window, or it refuses focus, open a new one at that chat.

const ICON = '/web/shared-assets/brand/icon-192.png';
const BADGE = '/web/push/badge-96.png';
// Shown when a message cannot be read: never nothing.
const FALLBACK = 'A chat has news for you';
// Where a tap leaves the chat to open for device.js (the same names are read there).
const OPENED_CACHE = 'webagent-push';
const OPENED_KEY = '/web/push/opened';
const CHAT_ID = /^[A-Za-z0-9-]{1,64}$/;
// The pages a notification may open instead of a chat.
const PAGE = /^\/(plans|notifications|(notifications|admin\/messages)\/[A-Za-z0-9-]{1,64})$/;
// The words of the button that tries again, and what it says in the chat.
const TRY_AGAIN = 'Try again';
// Name → words and, for a button that opens a page instead of the chat, that page.
const BUTTONS = {
  approve: ['Approve'], deny: ['Deny'], later: ['Remind me in 1 hour'], choice: [],
  review: ['Review'], answer: ['Answer'], result: ['See the result'], error: ['See what happened'], retry: [TRY_AGAIN],
  open: ['Open the chat'], join: ['Join the chat'], message: ['Read it'],
  model: ['See the agents', '/notifications'], limits: ['See my limits', '/plans'], all: ['See all', '/notifications'],
};
const SHOWN = 2;
const LATER_MINUTES = 60;
const LABEL_MAX = 30;
// The server's limits (docs/push-notifications.md): a title of 80 characters, a text of 160.
const TITLE_MAX = 80;
const BODY_MAX = 160;

const text = (value) => (typeof value === 'string' ? value : '');
/** `value` cut to `max` characters, never inside one (an emoji is one character here). */
const cut = (value, max) => Array.from(value).slice(0, max).join('');

/** The message a push carries, or null when it is missing or not JSON. */
function read(data) {
  try {
    const message = data ? data.json() : null;
    return message && typeof message === 'object' ? message : null;
  } catch {
    return null;
  }
}

/** Close the notifications shown under each of `places` (tags). */
async function closePlaces(places) {
  for (const place of Array.isArray(places) ? places : []) {
    if (typeof place !== 'string' || !place) continue;
    for (const shown of await self.registration.getNotifications({ tag: place })) shown.close();
  }
}

/** The buttons of `message` for showNotification, and what they answer. */
function buttonsOf(message) {
  const actions = [];
  const asks = {};
  for (const name of Array.isArray(message && message.buttons) ? message.buttons : []) {
    if (!Object.hasOwn(BUTTONS, name)) continue;
    if (name === 'choice') {
      const choice = message.choice;
      if (!choice || !Array.isArray(choice.options)) continue;
      asks.choice = { panel: text(choice.panel), revision: Number(choice.revision), options: choice.options.map((one) => text(one && one.id)) };
      choice.options.forEach((one, index) => actions.push({ action: 'choice:' + index, title: cut(text(one && one.label), LABEL_MAX) }));
    } else {
      actions.push({ action: name, title: BUTTONS[name][0] });
    }
  }
  if (CHAT_ID.test(text(message && message.approval))) asks.approval = message.approval;
  return { actions: actions.slice(0, SHOWN), asks };
}

async function show(data) {
  const message = read(data);
  const note = message && message.notification && typeof message.notification === 'object' ? message.notification : {};
  const title = cut(text(note.title), TITLE_MAX) || 'WebAgent';
  const body = cut(text(note.body), BODY_MAX) || (text(note.title) ? '' : FALLBACK);
  const tag = text(note.tag) || 'webagent';
  const event = text(message && message.event);
  const chat = text(message && message.chat);
  const page = text(message && message.page);
  if (message) await closePlaces(message.closed).catch(() => {});
  // A message with a higher `v` is still shown from its title and text.
  let repeat = false;
  if (event) {
    const shown = await self.registration.getNotifications({ tag }).catch(() => []);
    repeat = shown.some((notification) => notification.data && notification.data.event === event);
  }
  const { actions, asks } = buttonsOf(message);
  await self.registration.showNotification(title, {
    body,
    tag,
    renotify: true,
    silent: Boolean(note.silent) || repeat,
    icon: ICON,
    badge: BADGE,
    data: { event, chat: CHAT_ID.test(chat) ? chat : '', page: PAGE.test(page) ? page : '', ...asks },
    ...(actions.length ? { actions } : {}),
  });
}

/** Leave the chat or page a tap asked for where the app finds it, even if no message reaches it. */
async function remember(chat, page) {
  const cache = await caches.open(OPENED_CACHE);
  await cache.put(OPENED_KEY, new Response(JSON.stringify({ chat, page, at: Date.now() }), {
    headers: { 'content-type': 'application/json' },
  }));
}

/** An app window: top level, at /app or an agent's address, and not the embedded widget's sign-in popup. */
function isApp(client) {
  try {
    const url = new URL(client.url);
    return client.frameType !== 'nested' && url.origin === self.location.origin
      && (url.pathname === '/app' || url.pathname.startsWith('/agent/')) && !url.searchParams.has('embed_auth');
  } catch {
    return false;
  }
}

async function open(data) {
  const chat = data && CHAT_ID.test(text(data.chat)) ? data.chat : '';
  const page = data && PAGE.test(text(data.page)) ? data.page : '';
  if (chat || page) await remember(chat, page).catch(() => {});
  // Most recently focused first.
  const windows = (await self.clients.matchAll({ type: 'window', includeUncontrolled: true })).filter(isApp);
  if (windows.length) {
    try {
      const focused = (await windows[0].focus()) || windows[0];
      // Not awaited: a frozen tab answers late or never; device.js also reads the cache.
      focused.postMessage({ namespace: 'webagent.push', chat, page });
      return;
    } catch {
      // Focus was refused: open a window instead.
    }
  }
  const query = chat ? '?session_id=' + encodeURIComponent(chat) + '&from=push' : '?from=push';
  await self.clients.openWindow('/app' + query + (page ? '#' + page : ''));
}

async function call(path, options = {}) {
  const response = await fetch('/api/v3' + path, { credentials: 'same-origin', cache: 'no-store', ...options });
  const answer = await response.json().catch(() => ({}));
  if (!response.ok) throw Error(text(answer.error) || 'The app did not answer');
  return answer;
}

/** The request a button sends, as [path, body]; null for one that opens something. */
function request(action, data) {
  const id = self.crypto.randomUUID();
  if ((action === 'approve' || action === 'deny') && data.approval) {
    return ['/approvals/' + encodeURIComponent(data.approval) + '/decision', { decision: action, from: 'phone', client_request_id: id }];
  }
  if (action === 'later' && data.event) return ['/notifications/agents/later', { event: data.event, minutes: LATER_MINUTES }];
  if (action === 'retry' && data.chat) {
    return ['/sessions/' + encodeURIComponent(data.chat) + '/messages', { text: TRY_AGAIN, attachment_ids: [], client_message_id: id }];
  }
  const option = action.startsWith('choice:') && data.choice && data.choice.options[Number(action.slice(7))];
  if (option) {
    return ['/sessions/' + encodeURIComponent(data.chat) + '/components/' + encodeURIComponent(data.choice.panel) + '/answer',
      { answer: { option_id: option }, revision: data.choice.revision, client_message_id: id, attachment_ids: [] }];
  }
  return null;
}

async function press(action, notification) {
  const data = notification.data || {};
  const send = request(action, data);
  if (!send) return open({ ...data, page: (BUTTONS[action] && BUTTONS[action][1]) || data.page });
  try {
    const me = await call('/auth/me');
    if (!me.csrf_token) throw Error('Sign in to the app first');
    await call(send[0], { method: 'POST', headers: { 'content-type': 'application/json', 'x-csrf-token': me.csrf_token }, body: JSON.stringify(send[1]) });
    // Answered here: its entry is read, and it closes on the person's other devices.
    if (action !== 'later' && data.event) {
      await call('/notifications/agents/read', { method: 'POST', headers: { 'content-type': 'application/json', 'x-csrf-token': me.csrf_token }, body: JSON.stringify({ event: data.event }) }).catch(() => {});
    }
  } catch (error) {
    // Nothing is sent a second time from here: the app shows whether it arrived.
    await self.registration.showNotification(notification.title, {
      body: cut('That did not work: ' + error.message + '. Tap to open the app.', BODY_MAX),
      tag: notification.tag, icon: ICON, badge: BADGE, data: { event: data.event, chat: data.chat, page: data.page },
    });
  }
}

self.addEventListener('install', () => self.skipWaiting());
self.addEventListener('activate', (event) => event.waitUntil(self.clients.claim()));
self.addEventListener('push', (event) => event.waitUntil(show(event.data)));
self.addEventListener('notificationclick', (event) => {
  event.notification.close();
  event.waitUntil(event.action ? press(event.action, event.notification) : open(event.notification.data));
});
