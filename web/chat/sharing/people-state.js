// Who is in the open chat, as the server tells this reader: the one place that reads
// GET /sessions/{sid}/sharing for the header's Share, Request help and People buttons, their panels, the names on
// the messages and the composer's hint.
// It decides only what is drawn; the server decides who may do what.

import { idlePaused } from '../core/idle-pause.js';

// A fallback only: a change also arrives as `people` in the stream's session_updated (noticed()).
const REFRESH_MS = 15000;

/**
 * What the header buttons show for a `sharing` answer. Anything missing or unreadable hides them.
 * `help` is '' (hidden), 'ask', 'asked' while staff are awaited, or 'joined'. A request the agent
 * suggested (`asking`) is not asked yet: its owner still has to.
 */
export function headerView(data) {
  const people = data?.people;
  const joined = data?.access?.can_control === false;
  const shown = Boolean(people) && typeof people === 'object' && (people.shown === true || joined);
  const ask = data?.staff?.can_ask === true ? 'ask' : '';
  return {
    share: data?.access?.can_invite === true,
    help: { asking: 'ask', pending: 'asked', taken: 'joined' }[data?.help?.status] || ask,
    people: shown,
    unread: shown && Number.isSafeInteger(people.unread) && people.unread > 0 ? people.unread : 0,
  };
}

/** Draws `data` on the header buttons of the chat in `surface`. */
export function showHeaderButtons(surface, data) {
  const view = headerView(data);
  for (const button of surface.querySelectorAll('.chat-panel-head [data-chat-control]')) button.showSharing?.(view);
}

/**
 * The sharing state of one chat at a time. `open(id)` reads it, `refresh()` reads it again,
 * `noticed(people, help)` reads it when the stream's `{revision, last_seq}` or help request `{id, status}`
 * differs from what is held, and `subscribe(fn)` calls `fn(data)` now and on every change, `data` null while nothing is known.
 * Only the newest read counts: an answer overtaken by another read or another chat is dropped.
 */
export function createPeopleState({ client }) {
  let session = '';
  let data = null;
  let turn = 0;
  // The help request the stream named last: one this reader is not told about is read for once.
  let named = '';
  const listeners = new Set();
  const set = (next) => {
    data = next;
    for (const listener of listeners) listener(data);
  };
  async function refresh() {
    if (!session) return;
    turn += 1;
    const mine = turn;
    try {
      const next = await client.sharing(session);
      if (mine === turn) set(next);
    } catch (error) {
      if (mine !== turn) return;
      // No longer in this chat: nothing of it stays on screen. Another failure keeps what is known.
      if (error?.status === 403 || error?.status === 404) set(null);
      throw error;
    }
  }
  const request = (help) => (help?.status && help.status !== 'none' ? `${help.id} ${help.status}` : '');
  function disconnect() {
    named = '';
    turn += 1;
    session = '';
    set(null);
  }
  const timer = setInterval(() => {
    if (document.visibilityState !== 'hidden' && !idlePaused()) refresh().catch(() => {});
  }, REFRESH_MS);
  return {
    async open(id) {
      disconnect();
      session = id;
      await refresh();
    },
    refresh,
    noticed(people, help) {
      const persons = people && (people.revision !== data?.people?.revision || people.last_seq !== data?.people?.last_seq);
      const asked = help !== undefined && request(help) !== named && request(help) !== request(data?.help);
      if (help !== undefined) named = request(help);
      if (persons || asked) refresh().catch(() => {});
    },
    subscribe(listener) {
      listeners.add(listener);
      listener(data);
      return () => listeners.delete(listener);
    },
    disconnect,
    destroy() {
      clearInterval(timer);
      disconnect();
      listeners.clear();
    },
    get session() { return session; },
    get data() { return data; },
  };
}

/**
 * What the messages need to say who wrote them, or null in a chat that is only its owner's: the
 * reader's id (null until known) and each person's name and role.
 */
export function readersView(data) {
  if (data?.people?.shown !== true) return null;
  const people = Object.fromEntries((data.participants || []).map((person) => [person.user_id, { name: person.display_name, guest: person.guest === true, staff: person.role === 'staff' }]));
  return { reader: (data.participants || []).find((person) => person.you)?.user_id || null, people };
}

const HINT = 'Message the agent';

/**
 * The composer's hint while others are in the chat: it tells the box for the agent from the one for
 * the people. The composer rebuilds its field when it changes shape, so the hint is put back; alone
 * again, the field shows its own.
 */
export function watchComposerHint(composer) {
  let shown = false;
  const own = new WeakMap();
  const paint = () => {
    for (const field of composer.querySelectorAll('.composer-input')) {
      if (shown && field.placeholder !== HINT) { own.set(field, field.placeholder); field.placeholder = HINT; }
      else if (!shown && own.has(field)) { field.placeholder = own.get(field); own.delete(field); }
    }
  };
  const observer = new MutationObserver(paint);
  return {
    show(next) {
      if (next === shown) return;
      shown = next;
      paint();
      if (shown) observer.observe(composer, { childList: true, subtree: true });
      else observer.disconnect();
    },
    destroy() { this.show(false); },
  };
}
