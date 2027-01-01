// One notification as a card: who it is from, what happened, and what can be done about it without
// leaving the page. A card about an agent wears that agent's look (look.js). Used by the pop-ups
// (pops.js); the card itself decides nothing about where or how long it shows.
import { brand } from '../../shared-assets/brand/brand.js';
import { agentAvatarElement } from '../../components/agent-avatar/agent-avatar.js';
import { icon } from '../../components/icon/icon.js';
import { requestTouchVibration } from '../../components/vibrate/vibrate.js';
import { wearAgent } from './look.js';

/** Several alike from one agent share a card. */
const TOGETHER = {
  finished: (count) => `Finished ${count} tasks`,
  failed: (count) => `${count} tasks stopped or paused`,
  resumed: (count) => `${count} tasks continued`,
  scheduled: (count) => `${count} reminders and planned tasks`,
};
export const shares = (type) => Boolean(TOGETHER[type]);

const APP_ICONS = { security: 'shield', billing: 'coins', storage: 'server', model: 'cpu', message: 'message', team: 'message', announce: 'bell' };
// How long a card says what was done before it leaves.
const DONE_MS = 1800;

export function el(tag, className, text) {
  const node = document.createElement(tag);
  if (className) node.className = className;
  if (text !== undefined) node.textContent = text;
  return node;
}

export function button(label, className, onClick) {
  const node = el('button', className, label);
  node.type = 'button';
  node.addEventListener('click', (event) => { requestTouchVibration(event); onClick(node); });
  return node;
}

/** The picture of who it is from: the agent's own, or an icon for the app's kinds. */
export function face(item, size = 34) {
  if (item.agent) return agentAvatarElement(item.agent, size);
  const node = el('span', 'notice-face');
  node.setAttribute('aria-hidden', 'true');
  node.style.width = node.style.height = size + 'px';
  node.innerHTML = icon(APP_ICONS[item.type] || 'bell', Math.round(size / 2));
  return node;
}

/** When to be reminded: what it is called and the minutes until then. */
function laterChoices() {
  const morning = new Date();
  morning.setDate(morning.getDate() + 1);
  morning.setHours(8, 0, 0, 0);
  const time = morning.toLocaleTimeString([], { hour: 'numeric', minute: '2-digit' });
  return [['In 1 hour', 60], ['Tomorrow, ' + time, Math.max(1, Math.round((morning - Date.now()) / 60000))]];
}

/**
 * `item`: {type, severity, agent?: {id, name, avatar_color, avatar_image}, title, text, count}.
 * `open()` goes to what it is about, `close()` puts it away, `changed()` says its height changed,
 * `later(minutes)` puts it away for that long, when it can be; `answering(on)` that somebody is at it, `done()` that it was answered and may leave;
 * `wear(card, agent id)` dresses a card about an agent.
 */
export function createCard(item, { open, close = null, later = null, changed = () => {}, answering = () => {}, answered = () => {}, done = () => {}, wear = wearAgent }) {
  const card = el('article', 'notice-pop');
  card.dataset.severity = item.severity || 'info';
  if (item.agent) void wear(card, item.agent.id).then(changed);
  const many = item.count > 1;
  const who = el('span', 'notice-pop-face');
  who.append(face(item));
  if (['warning', 'critical'].includes(item.severity)) {
    const mark = el('i', 'notice-pop-mark', '!');
    mark.title = item.severity === 'critical' ? 'Problem' : 'Needs attention';
    who.append(mark);
  }
  const go = button('', 'notice-pop-open', () => open());
  go.append(el('small', '', item.agent ? item.agent.name || 'Agent' : brand.name),
    el('strong', '', many ? TOGETHER[item.type](item.count) : item.title),
    el('span', '', many ? `Newest: ${item.title}. ${item.text}` : item.text));
  const words = el('div', 'notice-pop-words');
  words.setAttribute('role', 'status');
  words.append(go);
  card.append(who, words);
  const tools = el('div', 'notice-pop-tools');
  if (close) {
    const shut = button('', 'btn btn-quiet btn-icon notice-pop-close', () => close());
    shut.setAttribute('aria-label', 'Dismiss');
    shut.innerHTML = icon('close', 16);
    tools.append(shut);
  }
  const row = el('div', 'notice-pop-answer');
  card.append(row);

  const put = (...nodes) => { row.replaceChildren(...nodes); changed(); };
  // What the card offered before "Remind me" took its place.
  let offered = [];

  if (later) {
    const clock = button('', 'btn btn-quiet btn-icon notice-pop-close', () => {
      const asking = clock.getAttribute('aria-expanded') === 'true';
      clock.setAttribute('aria-expanded', String(!asking));
      answering(!asking);
      if (asking) { put(...offered); return; }
      offered = [...row.childNodes];
      put(el('span', 'notice-pop-when', 'Remind me'), ...laterChoices().map(([label, minutes]) => button(label, 'btn btn-sm', () => void run(() => later(minutes)))));
    });
    clock.setAttribute('aria-label', 'Remind me later');
    clock.setAttribute('aria-expanded', 'false');
    clock.title = 'Remind me later';
    clock.innerHTML = icon('clock', 16);
    tools.append(clock);
  }
  if (tools.childNodes.length) card.append(tools);

  /** Runs one answer: busy meanwhile, then what was done, or why not with the buttons back. */
  async function run(work) {
    const controls = [...row.querySelectorAll('button, input')];
    for (const one of controls) one.disabled = true;
    row.querySelector('.notice-pop-error')?.remove();
    answering(true);
    try {
      const said = await work();
      const line = el('p', 'notice-pop-done');
      line.setAttribute('role', 'status');
      line.innerHTML = icon('check', 15);
      line.append(el('span', '', said));
      put(line);
      answered();
      setTimeout(done, DONE_MS);
    } catch (error) {
      for (const one of controls) one.disabled = false;
      const why = el('p', 'notice-pop-error', error.message);
      why.setAttribute('role', 'alert');
      row.append(why);
      changed();
      answering(false);
    }
  }

  function field(ways) {
    const form = el('form', 'notice-pop-reply');
    const input = el('input', 'ac-input');
    input.type = 'text';
    input.maxLength = 2000;
    input.autocomplete = 'off';
    input.placeholder = 'Write a reply';
    input.setAttribute('aria-label', ways.reply.label);
    const send = el('button', 'btn btn-sm btn-primary', 'Send');
    form.append(input, send);
    form.addEventListener('submit', (event) => {
      event.preventDefault();
      const text = input.value.trim();
      if (text) void run(() => ways.reply.send(text));
    });
    input.addEventListener('keydown', (event) => {
      if (event.key !== 'Escape') return;
      event.stopPropagation();
      answering(false);
      offer(ways);
    });
    put(form);
    answering(true);
    input.focus({ preventScroll: true });
  }

  /** Shows what `waysToAnswer` (answers.js) found. */
  function offer(ways) {
    const parts = ways.buttons.map((one) => button(one.label, 'btn btn-sm' + (one.main ? ' btn-primary' : ''), () => void run(one.run)));
    if (ways.reply) parts.push(button(ways.reply.label, 'btn btn-sm' + (parts.length ? '' : ' btn-primary'), () => field(ways)));
    if (ways.inChat) parts.push(button(ways.buttons.length ? 'See it in the chat' : 'Answer in the chat', 'btn btn-sm', () => open()));
    offered = [...(ways.detail ? [el('p', 'notice-pop-detail', ways.detail)] : []), ...parts];
    // Found while somebody chooses when to be reminded: it waits behind that.
    if (!row.querySelector('.notice-pop-when')) put(...offered);
  }

  return { element: card, offer };
}
