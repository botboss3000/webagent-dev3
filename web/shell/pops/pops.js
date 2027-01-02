// The pop-ups of the open app (docs/agent-notifications.md, "Pop-ups"): what the app says at the top
// left, what agents did at the top right, on a phone both in one stack. While the page is on screen
// the server is asked every few seconds what came since the last look; it leaves out what the person
// does not want as a pop-up. Messages and announcements come through notification-count.js.
import { api } from '../api.js';
import { openInChat } from '../open-chat.js';
import { causedHere } from '../../push/caused.js';
import { createNoticeStack } from '../../components/notice-stack/notice-stack.js';
import { when } from '../../pages/notifications/conversation.js';
import { kindName, kindOfNotice } from '../../pages/notifications/kinds.js';
import { waysToAnswer } from './answers.js';
import { createCard, shares } from './card.js';
import { forgetLooks } from './look.js';
import { ring, soundFor } from './sound.js';

const EVERY_MS = 10000;
const PHONE = '(max-width: 600px)';
const WAITS = ['needs', 'help'];

let person = null;
let pictures = () => [];
let choices = null;
let marks = null;
let asking = false;
let stacks = null;
// What is on screen: card id → {item, stack, busy}.
const shown = new Map();

function corner(side) {
  stacks ||= Object.fromEntries([['left', 'App notifications'], ['right', 'Agent notifications']].map(([edge, label]) => {
    const stack = createNoticeStack({ side: edge, label, onLeave: (id) => shown.delete(id) });
    document.body.append(stack.element);
    return [edge, stack];
  }));
  return stacks[window.matchMedia(PHONE).matches ? 'right' : side];
}

/** The chats on screen: nothing pops up about what the person is looking at. */
function onScreen() {
  const open = [...document.querySelectorAll('[data-chat-mount]')].filter((host) => host.dataset.session && host.getClientRects().length);
  return new Set(open.map((host) => host.dataset.session));
}

const read = (item) => {
  const path = item.agent ? '/notifications/agents/read' : '/notices/read';
  return Promise.all(item.entries.map((id) => api(path, 'POST', { id })))
    .then(() => window.dispatchEvent(new CustomEvent('v3-notices-read'))).catch(() => {});
};

/** Puts what a card stands for away for `minutes`; the server brings it back. */
async function putAway(item, minutes) {
  const tries = await Promise.allSettled(item.away.map((one) => api('/notifications/agents/later', 'POST', { ...one, minutes })));
  // One of several may be gone meanwhile: the others still come back.
  const put = tries.find((one) => one.status === 'fulfilled');
  if (!put) throw tries[0].reason;
  return 'Comes back ' + when(put.value.remind_at);
}

/** Shows one item; `item.key` names what a newer one replaces. */
function show(item) {
  const stack = corner(item.agent ? 'right' : 'left');
  const old = shown.get(item.key);
  // Somebody is writing an answer in it: the newer word waits on the Notifications page.
  if (old?.busy) return;
  if (old && shares(item.type)) {
    item.count = old.item.count + 1;
    item.entries = [...old.item.entries, ...item.entries];
    item.away = [...old.item.away, ...item.away];
  }
  const id = item.key;
  const card = createCard(item, {
    open: () => {
      stack.remove(id);
      if (item.count > 1) window.location.hash = '#/notifications';
      else if (item.session) void openInChat(item.session);
      else window.location.hash = item.href || '#/notifications';
      if (item.entries.length) void read(item);
    },
    close: () => stack.remove(id),
    later: item.away.length ? (minutes) => putAway(item, minutes) : null,
    changed: stack.layout,
    answering: (on) => { const entry = shown.get(id); if (entry) entry.busy = on; stack.hold(id, on); },
    answered: () => void read(item),
    done: () => stack.remove(id),
  });
  const waits = WAITS.includes(item.type) ? 'answer' : 'rest';
  stack.add(id, card.element, choices.stay?.[waits] ?? choices.defaults.stay[waits]);
  shown.set(id, { item, stack });
  if (item.entry && (WAITS.includes(item.type) || (item.type === 'failed' && item.count === 1))) {
    waysToAnswer(item.entry).then((ways) => { if (ways && shown.get(id)?.item === item) card.offer(ways); }).catch(() => {});
  }
}

function ofAgent(entry) {
  const known = pictures().find((one) => one.id === entry.agent.id);
  const key = shares(entry.type) ? `${entry.type}:${entry.agent.id}` : `chat:${entry.session_id}:${entry.type}`;
  return { key, type: entry.type, severity: entry.severity, title: entry.title || 'Chat', text: entry.text, count: 1,
    agent: { ...known, id: entry.agent.id, name: entry.agent.name || known?.name || 'Agent' }, session: entry.session_id, entries: entry.id ? [entry.id] : [],
    // How the server knows what is put away: its entry, or the chat somebody waits in.
    away: [entry.id ? { id: entry.id } : { chat: entry.session_id }], entry };
}

/** Somebody who asks for a person in a chat of an agent this person works for (GET /staff-requests). */
function ofPerson(request) {
  return ofAgent({ type: 'help', severity: 'warning', session_id: request.session_id, agent: request.agent,
    title: (request.person || 'Someone') + ' asks for a person', text: request.reason || 'They wait in a chat.' });
}

function ofApp(notice) {
  const type = kindOfNotice(notice.kind);
  const names = (notice.agents || []).map((one) => one.name);
  if (notice.agents_more) names.push(notice.agents_more + ' more');
  const affects = names.length ? (notice.kind === 'model_recovered' ? ' Back for ' : ' Affects ') + names.join(', ') + '.' : '';
  return { key: notice.model ? 'model:' + notice.model : 'notice:' + notice.id, type, severity: notice.severity,
    title: type ? kindName(type) : 'Notification', text: notice.message + affects, count: 1, entries: [notice.id], away: [{ notice: notice.id }] };
}

async function readChoices() {
  choices = await api('/notifications/choices');
  return choices;
}

async function look() {
  if (asking || document.hidden || !person) return;
  asking = true;
  const mine = person;
  try {
    const since = marks ? `?agents=${marks.agents}&notices=${marks.notices}&help=${marks.help}&back=${marks.back}` : '';
    const news = await api('/notifications/fresh' + since);
    if (mine !== person) return;
    const next = { agents: news.agents, notices: news.notices, help: news.help, back: news.back };
    const seen = onScreen();
    for (const [id, { item, stack }] of [...shown]) if (item.session && seen.has(item.session)) stack.remove(id);
    const caused = causedHere(person);
    const items = [...news.app.filter((one) => !caused.has(one.id)).map(ofApp),
      ...news.entries.filter((one) => !seen.has(one.session_id)).map(ofAgent),
      ...news.asked.filter((one) => !seen.has(one.session_id)).map(ofPerson)];
    if (items.length) await readChoices();
    if (mine !== person) return;
    // Only now can nothing fail any more: a failed look is made again from the old marks.
    marks = next;
    if (!items.length) return;
    items.forEach(show);
    // One sound for all that came together: that of the one on top.
    const top = items.at(-1);
    ring(soundFor(choices, top.type, top.agent?.id));
    window.dispatchEvent(new CustomEvent('v3-notices-read'));
  } catch {
    // The marks stay, so the next look brings it.
  } finally {
    asking = false;
  }
}

/** A message or an announcement (notification-count.js): `type` is message, announce or team. False when it could not be decided. */
export async function popMessage({ type, title, text, href }) {
  try {
    await readChoices();
    const known = type === 'team' ? 'message' : type;
    const shipped = choices.known.find((one) => one.id === known)?.popup;
    // In quiet hours it waits on the page.
    if (choices.quiet_now || !(choices.types[known]?.popup ?? shipped)) return true;
    show({ key: href, type, severity: 'info', title, text, href, count: 1, entries: [], away: [] });
    ring(soundFor(choices, known));
    return true;
  } catch { return false; }
}

/** Takes the pop-ups of a corner away: its list just opened. */
export function clearPops(side) {
  for (const [id, { item, stack }] of [...shown]) if ((item.agent ? 'right' : 'left') === side) stack.remove(id);
}

/** Starts for the signed-in person; `agents()` gives the agents of the side menu, for their pictures. */
export function startPops(me, agents) {
  if (!me?.csrf_token) return;
  const before = person;
  person = me;
  pictures = agents;
  marks = null;
  if (!before) {
    setInterval(() => void look(), EVERY_MS);
    document.addEventListener('visibilitychange', () => void look());
    window.addEventListener('focus', forgetLooks);
  }
  void look();
}
