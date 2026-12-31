// The Help and chats card: the privacy of new conversations (a draft edit), the people waiting for
// help, and the chats an operator can join. Read every minute while the page is in view; joining is
// announced in the chat. The returned function shows the draft on the privacy row.
import {createActionRow, createConfigList, createSelectRow} from '../../../components/config-rows/config-rows.js';
import {requestTouchVibration} from '../../../components/vibrate/vibrate.js';
import {openInChat} from '../../../shell/open-chat.js';
import {_fmtTime as ago} from '../../sessions/js/adapter.js';
import {recordBadge, recordCard, recordFoot} from '../../shared/settings-look/records.js';
import {mark} from './parts.js';

const REFRESH_MS = 60000;
const PRIVACY = [
  ['private', 'Private', 'Operators can open a new chat only when its owner asks for help.'],
  ['operator_reviewable', 'Operator-reviewable', 'Operators can join any new chat.'],
];

export function createChatsCard(stack, {agentId, agent, draft, request, visible}) {
  const {card, say} = recordCard(stack, 'Help and chats');
  const list = createConfigList(card, {label: 'Help and chats'});
  const foot = recordFoot(card);
  const saved = () => agent().member_access.conversation_privacy;
  const privacy = createSelectRow(list, {title: 'Conversation privacy', hint: ' ', options: PRIVACY, disabled: !agent().can_manage, draft: true,
    onSave: async value => draft.set('access/conversation_privacy', value, {saved: saved(), part: 'access', field: 'conversation_privacy',
      label: 'Conversation privacy → ' + PRIVACY.find(([id]) => id === value)[1]})});
  const path = '/agents/' + encodeURIComponent(agentId) + '/shared-sessions';
  let data = null;
  let extended = false; // Show more was pressed: later reads keep the older chats
  let busy = false;
  let ticks = [];
  let rows = [];
  const act = async (button, task) => {
    if (busy) return;
    busy = button.disabled = true;
    try { await task(); summary(); }
    catch (error) { say(error.message, true); }
    finally { busy = button.disabled = false; }
  };
  const open = (button, item) => act(button, async () => {
    if (!item.in_chat) {
      try { await request('/sessions/' + encodeURIComponent(item.session_id) + '/join', 'POST', {}); }
      catch (error) {
        if (error.status !== 404) throw error;
        await read();
        throw Error('This chat can’t be joined any more.');
      }
      await read().catch(() => {});
    }
    await openInChat(item.session_id);
  });
  const summary = () => {
    const waiting = data.requests.length;
    say((waiting ? waiting + (waiting === 1 ? ' person is' : ' people are') + ' waiting for help.' : 'Nobody is waiting for help.')
      + (data.chats.length || waiting || data.next != null ? ' Everyone in a chat sees when you join.' : ' No chats you can join.'));
  };
  function row(item, asked) {
    const person = item.person || 'Someone';
    const made = createActionRow(list, {title: person, hint: ' ', hover: false, actions: [{label: item.in_chat ? 'Open chat' : 'Join chat', kind: asked ? 'primary' : ''}]});
    const button = made.buttons[0];
    const hint = made.row.querySelector('.list-hint');
    button.setAttribute('aria-label', button.textContent + ' with ' + person);
    button.addEventListener('click', event => { requestTouchVibration(event); open(button, item); });
    if (asked) made.row.querySelector('.list-title').append(' ', recordBadge('Needs help', 'warning'));
    const tick = () => {
      hint.textContent = [asked ? 'asked ' + ago(asked.requested_at)
        : 'started ' + new Date(item.started_at * 1000).toLocaleDateString([], {dateStyle: 'medium'}) + ', last active ' + ago(item.last_active_at),
      asked?.reason, item.in_chat ? 'you’re in this chat' : ''].filter(Boolean).join(' · ');
    };
    tick();
    ticks.push(tick);
    return made.row;
  }
  function draw() {
    for (const element of rows) element.remove();
    ticks = [];
    const waiting = new Set(data.requests.map(item => item.session_id));
    rows = [...data.requests.map(item => row(item, item.request)), ...data.chats.filter(item => !waiting.has(item.session_id)).map(item => row(item))];
    foot.set([data.next != null && ['Show more', async event => act(event.currentTarget, async () => {
      const next = await request(path + '?before=' + encodeURIComponent(data.next));
      const ids = new Set(data.chats.map(chat => chat.session_id));
      data.chats.push(...next.chats.filter(chat => !ids.has(chat.session_id)));
      data.next = next.next;
      extended = true;
      draw();
    })]]);
  }
  // A read keeps the older chats Show more added, and redraws only when something changed.
  async function read() {
    const fresh = await request(path);
    const oldest = fresh.chats.at(-1)?.started_at;
    extended &&= fresh.next != null;
    if (extended) {
      const ids = new Set(fresh.chats.map(chat => chat.session_id));
      fresh.chats.push(...data.chats.filter(chat => !ids.has(chat.session_id) && (oldest === undefined || chat.started_at <= oldest)));
      fresh.next = data.next;
    }
    if (JSON.stringify(fresh) === JSON.stringify(data)) { for (const tick of ticks) tick(); return; }
    data = fresh;
    draw();
  }
  const load = async () => {
    if (busy) return;
    busy = true;
    try { await read(); summary(); }
    catch (error) { say('Chats could not be loaded: ' + error.message, true); }
    finally { busy = false; }
  };
  const timer = setInterval(() => {
    if (!card.isConnected) clearInterval(timer);
    else if (!document.hidden && visible()) load();
  }, REFRESH_MS);
  say('Loading…');
  load();
  return function show() {
    const value = draft.value('access/conversation_privacy', saved());
    privacy.setValue(value);
    privacy.row.querySelector('.list-hint').textContent = PRIVACY.find(([id]) => id === value)?.[2] || '';
    mark(privacy.row, draft.has('access/conversation_privacy'));
  };
}
