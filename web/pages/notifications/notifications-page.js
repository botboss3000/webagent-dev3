'use strict';
// Notifications: the person's messages with the team (messages.js), then their own notifications (changes to how the account signs
// in, storage nearly full, what an automatic cleanup removed, a device turned on for
// notifications), above them the people asking for help in chats of an agent this person works
// for, then, for administrators, the security alerts section from
// web/admin/notifications/alerts.js (served only to signed-in administrators) and their
// "Make a new notification key" button. An entry this browser caused (web/push/caused.js)
// shows as read here only. What the person's agents did stands among their notifications (news.js),
// and what they want to hear about is under Settings (choices.js; docs/agent-notifications.md).
import { brand } from '../../shared-assets/brand/brand.js';
import { causedHere } from '../../push/caused.js';
import { requestTouchVibration } from '../../components/vibrate/vibrate.js';
import { openInChat } from '../../shell/open-chat.js';
import { api } from '../../shell/api.js';
import { createChoices } from './choices.js';
import { agentSettings, SETTINGS } from './kinds.js';
import { createMessages } from './messages.js';
import { createNews } from './news.js';

const NOTICE_LABELS = {
  storage_level: 'Storage',
  storage_full: 'Storage full',
  storage_cleanup: 'Automatic cleanup',
  account_security: 'Account security',
  device: 'Device',
  model_inactive: 'Model inactive',
  model_recovered: 'Model recovered',
  model_closed: 'Model closed',
};
// Every notice about a plan, credit or payment (docs/billing.md).
const noticeLabel = kind => NOTICE_LABELS[kind] || (kind.startsWith('billing_') ? 'Plan and billing' : kind);

function el(tag, className, text) {
  const node = document.createElement(tag);
  if (className) node.className = className;
  if (text !== undefined) node.textContent = text;
  return node;
}

function when(seconds) {
  return new Date(seconds * 1000).toLocaleString([], {dateStyle: 'medium', timeStyle: 'short'});
}

export function start(mount) {
  // The lists, and beside them the open conversation (messages.js) and the settings (choices.js); one of them shows.
  const lists = el('div', 'alerts-lists');
  const talk = el('div', 'alerts-wrap msg-talk');
  const settings = el('div', 'alerts-wrap alerts-settings');
  settings.hidden = true;
  mount.replaceChildren(lists, talk, settings);
  const messages = createMessages({ list: lists, talk });
  let me = null;
  let timer = null;
  let keySection = null;
  // The person's agents, read once for each sign-in and again when one is added, renamed or removed.
  let people = [];
  let reading = null;
  const agents = () => people;
  agents.ready = () => {
    reading ||= api('/models/agents').then((data) => {
      people = (Array.isArray(data) ? data : data?.agents || []).map((one) => ({ id: String(one.id), name: String(one.name ?? 'Agent') }));
      news.agents(people);
    }).catch(() => { reading = null; });
    return reading;
  };
  const choices = createChoices({ place: settings, agents });
  const news = createNews({ appRow: (item) => noticeRow(item), markRead });
  // What stands before and after the person's own notifications; those stay in place, so an open filter is not closed by a refresh.
  const before = el('div', 'alerts-slot');
  const after = el('div', 'alerts-slot');
  const wrap = el('div', 'alerts-wrap');
  wrap.append(before, news.section, after);
  let help = { requests: [], count: 0 };

  async function markRead(path, body, button = el('button')) {
    button.disabled = true;
    try {
      const response = await fetch(path, {
        method: 'POST', credentials: 'same-origin',
        headers: {'Content-Type': 'application/json', 'x-csrf-token': me.csrf_token},
        body: JSON.stringify(body),
      });
      if (!response.ok) throw Error('Could not mark as read');
      // The number beside the sidebar link (web/shell/notification-count.js).
      window.dispatchEvent(new CustomEvent('v3-notices-read'));
      await load();
    } catch (error) {
      button.disabled = false;
      button.textContent = error.message;
    }
  }

  async function checkNow(item, button) {
    button.disabled = true;
    button.textContent = 'Checking…';
    try {
      const response = await fetch('/api/v3/notices/check', {
        method: 'POST', credentials: 'same-origin',
        headers: {'Content-Type': 'application/json', 'x-csrf-token': me.csrf_token},
        body: JSON.stringify({id: item.id}),
      });
      if (!response.ok) throw Error('Could not check the model');
    } catch (error) {
      button.disabled = false;
      button.textContent = error.message;
    }
  }

  function list(items, path, label) {
    const list = el('ul', 'alerts-list');
    list.append(...items.map((item) => rowOf(item, path, label)));
    return list;
  }

  /** The agents a model problem affects, each a link to its notification settings. */
  function affected(item) {
    const line = el('span', 'alert-reason', item.kind === 'model_recovered' ? 'Back for ' : 'Affects ');
    item.agents.forEach((one, index) => {
      const link = el('a', 'alerts-agent', one.name);
      link.href = agentSettings(one.id);
      line.append(index ? ', ' : '', link);
    });
    if (item.agents_more) line.append((item.agents.length ? ' and ' : '') + item.agents_more + (item.agents_more === 1 ? ' other agent' : ' other agents'));
    return line;
  }

  const noticeRow = (item) => rowOf(item, '/api/v3/notices/read', (one) => noticeLabel(one.kind));

  function rowOf(item, path, label) {
    const row = el('li', 'alert-item');
    row.dataset.severity = item.severity;
    row.dataset.read = String(item.read_at !== null);
    const top = el('div', 'alert-top');
    top.append(el('span', 'alert-message', item.message));
    if (item.action === 'check_model') {
      const check = el('button', 'btn btn-sm', 'Check now');
      check.type = 'button';
      check.onclick = () => checkNow(item, check);
      top.append(check);
    }
    // An entry about a plan or payment can be asked about; the answer comes as a conversation.
    const reply = path === '/api/v3/notices/read' && item.kind.startsWith('billing_') && messages.replyTo();
    if (reply) {
      const ask = el('button', 'btn btn-sm', 'Reply');
      ask.type = 'button';
      ask.onclick = (event) => { requestTouchVibration(event); reply(noticeLabel(item.kind), item.message); };
      top.append(ask);
    }
    if (item.read_at === null) {
      const read = el('button', 'btn btn-sm', 'Mark read');
      read.type = 'button';
      read.onclick = () => markRead(path, {id: item.id}, read);
      top.append(read);
    }
    row.append(top);
    if (item.agents?.length || item.agents_more) row.append(affected(item));
    row.append(el('span', 'alert-meta', when(item.created_at) + ' · ' + label(item)));
    return row;
  }

  function header(title, unread, path) {
    const head = el('div', 'alerts-head');
    head.append(el('h2', '', title + (unread ? ' (' + unread + ' unread)' : '')));
    if (unread) {
      const all = el('button', 'btn btn-sm', 'Mark all read');
      all.type = 'button';
      all.onclick = () => markRead(path, {}, all);
      head.append(all);
    }
    return head;
  }

  /** The links to the settings of this page and to those of the devices. */
  function links() {
    const line = el('p', 'alerts-chat-news');
    const own = el('a', '', 'Notification settings');
    own.href = SETTINGS;
    const devices = el('a', '', 'Notifications on your devices');
    devices.href = '#/account';
    line.append(own, ' \u00b7 ', devices);
    return line;
  }

  /** Administrators: replace the server's notification key after a theft. */
  function newKey() {
    const section = el('section', 'alerts-push-key');
    section.append(el('h2', '', 'Notification Key'));
    section.append(el('p', 'alerts-empty', 'Make a new key if the server\u2019s notification key may have been stolen. '
      + `Devices get nothing until ${brand.name} is opened on them again, which switches them to the new key. `
      + 'Until then, a stolen key stays usable against a device.'));
    const button = el('button', 'btn btn-sm', 'Make a new notification key');
    button.type = 'button';
    const status = el('p', 'alerts-empty');
    status.setAttribute('role', 'status');
    button.onclick = async () => {
      if (!window.confirm(`Make a new notification key? Every device needs ${brand.name} opened on it again.`)) return;
      button.disabled = true;
      try {
        const response = await fetch('/api/v3/admin/push/new-key', {
          method: 'POST', credentials: 'same-origin',
          headers: {'Content-Type': 'application/json', 'x-csrf-token': me.csrf_token},
          body: '{}',
        });
        status.textContent = response.ok ? 'A new notification key was made.' : 'The key could not be replaced.';
      } catch {
        status.textContent = 'The key could not be replaced.';
      }
      button.disabled = false;
    };
    section.append(button, status);
    return section;
  }

  /** People waiting for someone from the team. An entry goes by itself when someone joins or the
   *  request ends. */
  function renderHelp() {
    const section = el('section', 'alerts-help-requests');
    section.append(el('h2', '', 'People Asking For Help (' + help.count + ')'));
    const items = el('ul', 'alerts-list');
    for (const item of help.requests) {
      const row = el('li', 'alert-item');
      row.dataset.severity = 'warning';
      row.dataset.read = 'false';
      const open = el('button', 'btn btn-sm', 'Open chat');
      open.type = 'button';
      open.onclick = async (event) => {
        requestTouchVibration(event);
        open.disabled = true;
        try {
          await openInChat(item.session_id);
        } catch (error) {
          status.textContent = error.message;
        }
        open.disabled = false;
      };
      const top = el('div', 'alert-top');
      const status = el('span', 'alert-meta');
      status.setAttribute('role', 'status');
      top.append(el('span', 'alert-message', (item.person || 'Someone') + ' asks for help with ' + item.agent.name), open);
      row.append(top);
      if (item.reason) row.append(el('span', 'alert-reason', 'Reason: ' + item.reason));
      row.append(el('span', 'alert-meta', when(item.requested_at)), status);
      items.append(row);
    }
    section.append(items);
    return section;
  }

  /** Administrators: conversations that wait for an answer from the team. */
  function teamWaits(count) {
    const line = el('p', 'alerts-chat-news', count === 1 ? '1 conversation waits for the team. ' : count + ' conversations wait for the team. ');
    const open = el('a', '', 'Open Messages');
    open.href = '#/admin/messages';
    line.append(open);
    return line;
  }

  async function read(path) {
    const response = await fetch(path, {credentials: 'same-origin', cache: 'no-store'});
    if (!response.ok) throw Error('Notifications unavailable');
    return response.json();
  }

  /** `page` with the unread entries this browser caused shown as read, and not counted. */
  function seenHere(page) {
    const caused = causedHere(me);
    const mine = page.notices.filter(item => item.read_at === null && caused.has(item.id));
    if (!mine.length) return page;
    return {
      ...page,
      unread: Math.max(0, page.unread - mine.length),
      notices: page.notices.map(item => (mine.includes(item) ? {...item, read_at: item.created_at} : item)),
    };
  }

  async function load() {
    const [conversations, team, all, waiting, alerts, section] = await Promise.all([
      messages.sections(),
      me.is_admin ? read('/api/v3/admin/messages').catch(() => null) : null,
      read('/api/v3/notices'),
      // The last known list stays when this read fails, so the notifications below still show.
      read('/api/v3/staff-requests').catch(() => help),
      me.is_admin ? read('/api/v3/admin/alerts') : null,
      // Missing for any sign-in the server does not treat as an administrator's own.
      me.is_admin ? import('../../admin/notifications/alerts.js').catch(() => null) : null,
    ]);
    const notices = seenHere(all);
    const shown = section ? alerts : null;
    help = waiting;
    await news.refresh(notices);
    before.replaceChildren(links(), ...(help.count ? [renderHelp()] : []),
      ...(team?.counts.waiting_for_us ? [teamWaits(team.counts.waiting_for_us)] : []), ...conversations);
    after.replaceChildren(...(shown ? section.renderAlerts(shown, {el, header, list}) : []));
    // Kept across the minute's refresh, so a confirmation on screen is not lost.
    if (me.is_admin) {
      keySection ||= newKey();
      after.append(keySection);
    }
    if (wrap.parentNode !== lists) lists.replaceChildren(wrap);
  }

  async function syncIdentity() {
    clearInterval(timer);
    timer = null;
    keySection = null;
    help = { requests: [], count: 0 };
    lists.replaceChildren();
    reading = null;
    choices.forget();
    const response = await fetch('/api/v3/auth/me', {credentials: 'same-origin'});
    me = response.ok ? await response.json() : null;
    if (!me?.csrf_token) return;
    const refresh = () => load().catch(error => { lists.textContent = error.message; });
    messages.show();
    void choices.show();
    void agents.ready();
    await refresh();
    timer = setInterval(() => {
      if (document.hidden) return;
      void refresh();
      messages.refresh().catch(() => {});
    }, 60000);
  }
  window.addEventListener('v3-identity-changed', () => { void syncIdentity(); });
  window.addEventListener('v3-csrf-changed', (event) => { if (me) me.csrf_token = event.detail.token; });
  document.addEventListener('visibilitychange', () => {
    if (document.hidden || !timer) return;
    load().catch(() => {});
    messages.refresh().catch(() => {});
  });
  // An agent was made or renamed.
  for (const change of ['v3:agents-changed', 'v3:agent-identity-changed']) {
    window.addEventListener(change, () => { reading = null; if (me?.csrf_token) void agents.ready(); });
  }
  // web/push/caused.js found the entry this browser just caused.
  window.addEventListener('v3-notices-changed', () => {
    if (me?.csrf_token) load().catch(() => {});
  });
  // A message arrived (web/shell/message-popup.js), or a conversation was left for the list (messages.js).
  window.addEventListener('v3-messages-changed', () => {
    if (!me?.csrf_token) return;
    load().catch(() => {});
    messages.refresh().catch(() => {});
  });
  void syncIdentity();
}
