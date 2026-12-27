// The Request help panel: asks a person from the agent's team to join the open chat, says how the
// open request stands, and ends it. In a private chat, or one its owner closed to the team, asking
// also lets them in, so the button says that and the request carries the owner's yes.

import { requestTouchVibration } from '../../components/vibrate/vibrate.js';
import { agentName, helpError, ownerName, readerIsOwner, readerIsStaff, staffMayCome, teamLine } from './help.js';
import { transient } from '../session/send.js';
import { button, dayTime, node } from './panel-frame.js';

export const title = 'Request help';

/**
 * What the panel says for a `/sharing` answer: `text` paragraphs, then the button `press` with what
 * it does (`ask`, `open` when the owner also lets the team in, or `end`), then `foot`. Null when
 * there is nothing to say: no request, and this reader cannot ask.
 */
export function helpView(data, agent) {
  const staff = data.staff || {};
  const help = data.help || {};
  const end = (label) => (staff.can_close === true ? { does: 'end', label } : null);
  const foot = staffMayCome(data) ? teamLine(agent) : staff.private === true && readerIsOwner(data) ? 'The team can\'t open this chat unless you ask for help.' : '';
  if (help.status === 'pending') {
    return { text: [`Help asked ${dayTime(help.requested_at)}. The team was alerted. You'll see it here when someone joins.`], press: end('Cancel request'), foot };
  }
  if (help.status === 'taken') {
    const name = help.taken_by?.display_name;
    const text = [`${name ? `${name} from the team` : 'Someone from the team'} joined ${dayTime(help.taken_at)}.`];
    if (staff.private === true) text.push(`This chat becomes private again when ${staff.can_close === true ? 'you close the request' : 'the request is closed'}.`);
    return { text, press: end('Close request'), foot };
  }
  if (staff.can_ask !== true || readerIsStaff(data)) return null;
  if (staff.may_open !== true) return { text: [`Only ${ownerName(data)} can let the team into this chat.`], press: null, foot: '' };
  const text = help.status === 'expired' ? [`Nobody joined within ${staff.open_days} ${staff.open_days === 1 ? 'day' : 'days'}. You can ask again.`] : [];
  if (staff.closed === true) {
    text.push('You removed the team from this chat. If you ask for help, they can join and read all of it again.');
    return { text, press: { does: 'open', label: 'Let them in and request help' }, foot: '' };
  }
  if (staff.private === true) {
    text.push(`This chat is private. If you ask for help, the team behind ${agent} can open this one chat and read all of it. It becomes private again when the request is closed.`);
    return { text, press: { does: 'open', label: 'Open this chat and request help' }, foot };
  }
  if (!text.length) text.push(`Ask a person from the team behind ${agent} to join this chat. They can read all of it and write here.`);
  return { text, press: { does: 'ask', label: 'Request help' }, foot };
}

export function fill({ body, close, people, surface, client }) {
  const session = people.session;
  const agent = agentName(surface);
  const state = node('div', 'share-part');
  state.setAttribute('role', 'status');
  const press = button('', (event) => { requestTouchVibration(event); void act(); }, 'btn');
  const failed = node('p', 'share-error');
  failed.setAttribute('role', 'alert');
  const foot = node('p', 'share-hint');
  body.append(state, press, failed, foot);
  let view = null;
  let shown = '';
  let busy = false;
  // The same press tried again carries the same id, so it never makes a second request.
  let attempt = null;
  async function act() {
    if (busy || !view?.press) return;
    const { does } = view.press;
    const help = people.data.help || {};
    busy = press.disabled = true;
    failed.textContent = '';
    try {
      if (does === 'end') await client.closeHelp(session, { request_id: help.id });
      // The agent's own suggestion is the open request: the owner's yes answers it.
      else if (help.status === 'asking') await client.answerHelp(session, { request_id: help.id, allow: true });
      else {
        attempt ||= crypto.randomUUID();
        await client.help(session, { client_request_id: attempt, ...(does === 'open' ? { open: true } : {}) });
      }
      attempt = null;
      await people.refresh().catch(() => {});
    } catch (error) {
      const { text, stale } = helpError(error);
      if (!transient(error)) attempt = null;
      if (stale) await people.refresh().catch(() => {});
      failed.textContent = text;
    } finally { busy = press.disabled = false; }
  }
  return people.subscribe((data) => {
    view = data && people.session === session ? helpView(data, agent) : null;
    // Another chat, no longer in this one, or nothing left to ask or to follow.
    if (!view) { setTimeout(close); return; }
    const same = JSON.stringify(view);
    if (same === shown) return;
    shown = same;
    state.replaceChildren(...view.text.map((text) => node('p', '', text)));
    press.hidden = !view.press;
    press.textContent = view.press?.label || '';
    press.className = view.press?.does === 'end' ? 'btn' : 'btn btn-primary';
    foot.textContent = view.foot;
    foot.hidden = !view.foot;
  });
}
