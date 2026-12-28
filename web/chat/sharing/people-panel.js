// The People panel: what the people in the chat write to each other, which the agent never reads,
// and who is in the chat. Names and texts are only ever set as text. The state (people-state.js)
// says when there is something new; the panel then reads what came after the last row it holds.

import { confirmDialog } from '../../components/confirm-dialog/confirm-dialog.js';
import { requestTouchVibration } from '../../components/vibrate/vibrate.js';
import { enterSubmits } from '../core/composer-enter.js';
import { agentName, staffMayCome, teamLine } from './help.js';
import { leaveChat } from './leave-chat.js';
import { button, dayTime, node } from './panel-frame.js';
import { chatShown } from './people-state.js';

export const title = 'People';

// Text not sent yet, per chat, kept while the panel is closed.
const unsent = new Map();
// How near the end (px) counts as reading the newest message.
const END_PX = 40;
// The server's page size (client.peopleMessages).
const PAGE = 50;
const LINES = { joined: 'joined', left: 'left', removed: 'was removed' };
const ROLES = { owner: 'Owner', staff: 'Staff' };

/** What a person's row says beside the name. */
const tags = (person) => [ROLES[person.role] || (person.guest && person.display_name !== 'Guest' ? 'Guest' : ''), person.you ? 'you' : ''].filter(Boolean);

export function fill({ body, close, people, surface, client }) {
  const session = people.session;
  const me = () => people.data?.participants?.find((person) => person.you);
  body.classList.add('has-messages');

  const intro = node('p', 'share-hint', 'Only people see these messages. The agent never reads them.');
  const later = node('p', 'share-hint', 'You see messages from when you joined.');
  const list = node('div', 'people-messages');
  list.setAttribute('role', 'log');
  list.setAttribute('aria-label', 'Messages between people');
  list.tabIndex = 0;
  const empty = node('p', 'share-hint people-empty', 'No messages yet.');
  empty.hidden = true;
  const failed = node('p', 'share-error');
  failed.setAttribute('role', 'alert');

  // The rows held, by seq; a row is drawn once and never changes.
  const rows = new Map();
  let first = 0;
  let last = 0;
  let oldest = true;
  function rowOf(message) {
    if (message.kind === 'line') return node('p', 'people-line', message.text || `${message.author_name} ${LINES[message.event] || ''}`.trim());
    const mine = message.author_id === me()?.user_id;
    const row = node('div', 'people-message' + (mine ? ' is-mine' : ''));
    const head = node('p', 'people-message-head');
    head.append(node('span', 'people-message-name', mine ? 'You' : message.author_name + (message.guest && message.author_name !== 'Guest' ? ' (guest)' : '')), node('time', '', dayTime(message.created_at)));
    row.append(head, node('p', 'people-message-text', message.text));
    return row;
  }
  function take(messages) {
    const atEnd = list.scrollHeight - list.scrollTop - list.clientHeight < END_PX;
    const fromEnd = list.scrollHeight - list.scrollTop;
    let earlier = false;
    for (const message of messages) {
      if (rows.has(message.seq)) continue;
      const row = rowOf(message);
      row.dataset.seq = message.seq;
      const next = [...list.children].find((item) => Number(item.dataset.seq) > message.seq);
      if (next && message.seq < first) earlier = true;
      list.insertBefore(row, next || null);
      rows.set(message.seq, row);
    }
    const held = [...rows.keys()];
    if (held.length) { first = Math.min(...held); last = Math.max(...held); }
    empty.hidden = rows.size > 0;
    if (atEnd && !earlier) list.scrollTop = list.scrollHeight;
    else if (earlier) list.scrollTop = list.scrollHeight - fromEnd;
  }
  let marked = 0;
  function markRead() {
    if (last <= marked || !chatShown(surface) || !open) return;
    const seq = marked = last;
    client.readPeople(session, seq).then(() => people.refresh()).catch(() => { if (marked === seq) marked = 0; });
  }
  let open = true;
  let reading = null;
  let asked = false;
  // One read at a time; a page as long as the limit may have more behind it.
  function read(place) {
    asked = true;
    return reading ||= (async () => {
      try {
        let page;
        do {
          page = await client.peopleMessages(session, place || (last ? { after: last } : {}));
          if (!open) return;
          failed.textContent = '';
          const from = first;
          take(page.messages);
          if (place || !from) oldest = page.messages.length < PAGE || (page.first_seq > 0 && first <= page.first_seq);
        } while (!place && last && page.messages.length === PAGE && last < page.last_seq);
        markRead();
      } catch (error) {
        asked = false;
        if (open && error.status !== 404) failed.textContent = 'The messages could not be read. Trying again soon.';
      } finally { reading = null; }
    })();
  }
  list.addEventListener('scroll', () => { if (list.scrollTop < 80 && !oldest) void read({ before: first }); }, { passive: true });

  // Writing: the text stays until the server has it.
  const form = node('div', 'people-write');
  const field = node('textarea', 'ac-input ac-input-lg people-field');
  field.rows = 2;
  field.placeholder = 'Write to the people here';
  field.setAttribute('aria-label', 'Write to the people here');
  field.value = unsent.get(session) || '';
  const send = button('Send', (event) => { requestTouchVibration(event); void post(); }, 'btn btn-primary');
  form.append(field, send);
  const notSent = node('p', 'share-error');
  notSent.setAttribute('role', 'alert');
  const ready = () => { send.disabled = sending || !field.value.trim(); };
  let sending = false;
  // The same text tried again carries the same id, so it is never posted twice.
  let attempt = null;
  async function post() {
    const text = field.value.trim();
    if (!text || sending) return;
    sending = true;
    ready();
    notSent.textContent = '';
    if (attempt?.text !== text) attempt = { text, id: crypto.randomUUID() };
    try {
      const row = await client.writePeople(session, { client_message_id: attempt.id, text });
      attempt = null;
      if (field.value.trim() === text) field.value = '';
      unsent.set(session, field.value);
      // A row between the last one held and this one comes with the next read.
      if (open) { list.scrollTop = list.scrollHeight; if (row.seq === last + 1 || !last) take([row]); void read(); }
    } catch (error) {
      // A text the server refuses as it is (too long) says why; trying it again would not help.
      notSent.textContent = error.status === 429 ? 'You\'re sending too fast. Wait a moment.' : error.status === 400 ? error.message : 'Not sent. Try again.';
    } finally { sending = false; ready(); }
  }
  field.addEventListener('input', () => { unsent.set(session, field.value); ready(); });
  field.addEventListener('keydown', (event) => {
    if (!enterSubmits(event, 'auto', matchMedia('(pointer: coarse)').matches)) return;
    event.preventDefault();
    void post();
  });
  ready();

  // Who is in the chat: a row stays the same element while the person does.
  const inside = node('section', 'people-in');
  const count = node('h3');
  const persons = node('div', 'people-list');
  const actionError = node('p', 'share-error');
  actionError.setAttribute('role', 'alert');
  const act = async (from, work) => {
    actionError.textContent = '';
    from.disabled = true;
    try { await work(); } catch { actionError.textContent = 'That didn\'t work. Try again.'; } finally { from.disabled = false; }
  };
  const leave = button('Leave chat', (event) => { requestTouchVibration(event); void act(leave, () => leaveChat(session, leave, surface.chatLeaving)); }, 'btn btn-danger people-leave');
  // The lasting copy of the line shown when the chat is opened (staff-notices.js).
  const team = node('p', 'share-hint', teamLine(agentName(surface)));
  inside.append(count, persons, team, leave, actionError);
  const drawn = new Map();
  function personRow(person) {
    const row = node('div', 'people-person');
    const name = node('span', 'people-person-name', person.display_name);
    row.append(name, ...tags(person).map((tag) => node('span', 'people-tag', tag)));
    if (people.data.access?.can_remove === true && person.role !== 'owner') {
      const remove = button('Remove', async (event) => {
        requestTouchVibration(event);
        if (!await confirmDialog({ title: `Remove ${person.display_name}?`, approveLabel: 'Remove', danger: true, from: remove,
          text: person.role === 'staff' ? 'The whole team loses access to this chat. They can\'t come back unless you ask for help again.'
            : `They lose access to this chat and their unfinished requests stop. All open links are turned off, so ${person.display_name} needs a new one.` })) return;
        void act(remove, async () => { await client.removePerson(session, person.user_id); await people.refresh().catch(() => {}); });
      }, 'btn btn-sm');
      remove.setAttribute('aria-label', `Remove ${person.display_name}`);
      row.append(remove);
    }
    return row;
  }
  function paintPeople(data) {
    const all = data.participants || [];
    count.textContent = `In this chat (${all.length})`;
    for (const [id, held] of drawn) if (!all.some((person) => person.user_id === id)) { held.row.remove(); drawn.delete(id); }
    all.forEach((person, index) => {
      const same = JSON.stringify([person, data.access?.can_remove]);
      let held = drawn.get(person.user_id);
      if (held?.same !== same) {
        const row = personRow(person);
        held?.row.replaceWith(row);
        held = { row, same };
        drawn.set(person.user_id, held);
      }
      if (persons.children[index] !== held.row) persons.insertBefore(held.row, persons.children[index] || null);
    });
    team.hidden = !staffMayCome(data);
    leave.hidden = data.access?.can_leave !== true;
  }

  const talk = node('div', 'people-talk');
  talk.append(empty, list, failed, form, notSent);
  body.append(intro, later, talk, inside);
  const onVisible = () => markRead();
  for (const type of ['visibilitychange', 'v3:chat-visibility']) document.addEventListener(type, onVisible);
  const stop = people.subscribe((data) => {
    // Another chat, or no longer in this one (session.js says so in the chat).
    if (!data || people.session !== session) { setTimeout(close); return; }
    later.hidden = data.history_from !== true;
    paintPeople(data);
    if (!asked || (data.people?.last_seq || 0) > last) void read();
  });
  return () => { open = false; stop(); for (const type of ['visibilitychange', 'v3:chat-visibility']) document.removeEventListener(type, onVisible); };
}
