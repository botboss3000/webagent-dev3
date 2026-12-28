// What the open chat says about the team behind the agent outside the panels: the line over the
// messages each time the chat is opened (staff may join), the card for its owner when the agent
// suggests asking a person, and the first-time card for staff who joined. Names, and the reason the
// agent gives, are only ever set as text.

import { createChatAction } from '../core/chat-action-panel.js';
import { agentName, helpError, ownerName, readerIsOwner, readerIsStaff, staffMayCome } from './help.js';
import { node } from './panel-frame.js';
import { chatShown, headerView } from './people-state.js';

const LINE_MS = 2000;

/** A card above the composer that is its text and its buttons: the title is only spoken. */
function card({ title, message, more = '', actions }) {
  const body = more ? node('p', 'chat-action-message', more) : null;
  const element = createChatAction({ title, message, body, actions });
  element.querySelector('.chat-action-heading').remove();
  element.classList.add('staff-card');
  return element;
}

const noteKey = (user, session) => `v3.chat.staff-note.${user}.${session}`;
const noted = (key) => { try { return localStorage.getItem(key) === '1'; } catch { return false; } };
// A website's side panel is loaded again on every page of the website: there the line shows once per visit (this tab) and chat,
// unless no button leads to its lasting copy.
const toldKey = (session) => `v3.chat.staff-line.${session}`;
const told = (session) => { try { return sessionStorage.getItem(toldKey(session)) === '1'; } catch { return false; } };
const keepTold = (session) => { try { sessionStorage.setItem(toldKey(session), '1'); } catch { /* It shows again on the next page. */ } };
const keepNoted = (key) => { try { localStorage.setItem(key, '1'); } catch { /* It shows again next time. */ } };

/** Whether a button opens a panel with the lasting copy of the line. */
const lasting = (data) => { const view = headerView(data); return Boolean(view.help) || view.people; };

/** `opened` is false when the same chat is only attached again. Returns the function that takes all of it away. */
export function mountStaffNotices({ surface, band, client, people, user, opened }) {
  const session = people.session;
  const onWebsite = 'embedVisible' in surface.dataset;
  // In the page before it has words, so a screen reader hears them arrive.
  const line = node('p', 'chat-staff-line');
  line.setAttribute('role', 'status');
  surface.querySelector('.chat-panel-head')?.append(line);
  let timer = null;
  function showLine(text) {
    // Nobody reads it in a hidden tab, a closed window or behind the loading screen: it waits.
    if (!chatShown(surface) || document.getElementById('boot-curtain')) { timer = setTimeout(showLine, 200, text); return; }
    line.textContent = text;
    if (onWebsite) keepTold(session);
    timer = setTimeout(() => {
      line.classList.add('is-leaving');
      timer = setTimeout(() => line.remove(), matchMedia('(prefers-reduced-motion: reduce)').matches ? 0 : 300);
    }, LINE_MS);
  }

  let first = true;
  let asking = null;
  let askingId = '';
  let note = null;
  const key = noteKey(user, session);
  function askCard(data) {
    const { id, reason } = data.help;
    const agent = agentName(surface);
    const answer = async (allow) => {
      const buttons = [...asking.querySelectorAll('button')];
      const at = asking;
      for (const button of buttons) button.disabled = true;
      at.querySelector('[role="alert"]')?.remove();
      try {
        await client.answerHelp(session, { request_id: id, allow });
        await people.refresh().catch(() => {});
      } catch (error) {
        const { text, stale } = helpError(error);
        const told = node('p', 'chat-action-message', text);
        told.setAttribute('role', 'alert');
        at.querySelector('.chat-action-actions').before(told);
        if (stale) await people.refresh().catch(() => {});
      } finally { for (const button of buttons) button.disabled = false; }
    };
    return card({
      title: 'Ask a person for help',
      message: `${agent} suggests asking a person for help. This opens the chat to the team behind ${agent} until the request is closed.`,
      more: reason ? `Reason: ${reason}` : '',
      actions: [{ label: 'Not now', kind: 'neutral', run: () => answer(false) }, { label: 'Ask for help', kind: 'approve', run: () => answer(true) }],
    });
  }
  const stop = people.subscribe((data) => {
    if (data && first) {
      first = false;
      if (opened && staffMayCome(data) && !(onWebsite && told(session) && lasting(data))) showLine(`The team behind ${agentName(surface)} can join this chat. You'll see it when someone does.`);
    }
    const id = data?.help?.status === 'asking' && readerIsOwner(data) ? data.help.id : '';
    if (id !== askingId) {
      askingId = id;
      asking?.remove();
      asking = id ? askCard(data) : null;
      if (asking) band.append(asking);
    }
    if (!readerIsStaff(data)) { note?.remove(); note = null; } else if (!note && !noted(key)) {
      const person = ownerName(data);
      note = card({
        title: 'You are staff in this chat',
        message: `You're in ${person}'s chat as staff. They see everything you write and everything the agent answers you. ${person} approves actions the agent takes for you.`,
        actions: [{ label: 'Got it', kind: 'approve', run: () => { keepNoted(key); note.remove(); note = null; } }],
      });
      band.append(note);
    }
  });
  return () => { stop(); clearTimeout(timer); line.remove(); asking?.remove(); note?.remove(); };
}
