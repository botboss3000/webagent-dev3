// The chat of an outside agent (docs/outside-agents.md), for the person it works for: which of
// their messages it has not read yet, who the composer writes to, and "Let NAME continue" after a
// Stop. Every snapshot carries `outside` for such a chat only; without it nothing here shows.
// The agent chose its own name, so it is only ever set as text.
import { createChatAction } from '../core/chat-action-panel.js';

const STYLES = new URL('./outside-chat.css', import.meta.url).href;

function styles() {
  if (document.querySelector(`link[href="${STYLES}"]`)) return;
  document.head.append(Object.assign(document.createElement('link'), { rel: 'stylesheet', href: STYLES }));
}

/** The card that lets NAME go on after the person's Stop, for the standing request `held`. */
export function continueCard({ name, sessionId, held, request, refresh }) {
  styles();
  const release = async () => {
    const button = card.querySelector('button'), message = card.querySelector('.chat-action-message');
    button.disabled = true;
    try {
      await request(`/outside-agents/chats/${encodeURIComponent(sessionId)}/continue`, 'POST', { request_id: held });
      refresh();
    } catch (error) {
      message.textContent = error?.message || 'This did not work. Try again.';
      message.setAttribute('role', 'alert');
      button.disabled = false;
    }
  };
  const card = createChatAction({
    title: `You stopped ${name}`,
    message: `${name} can start nothing new here or in its other chats until you let it continue.`,
    actions: [{ label: `Let ${name} continue`, kind: 'approve', run: release }],
  });
  card.classList.add('outside-held');
  return card;
}

export function mountOutsideChat({ composer, band, list, sessionId, request, canControl, refresh, placePanels }) {
  let name = '', direct = false, unread = new Set(), held = '', card = null, plain = null, line = null;
  const field = () => composer.querySelector('.composer-input');
  // In a direct chat no agent of this app answers: the field and the line under it say who does.
  // The composer may rebuild its field, which brings the ordinary placeholder back.
  const address = () => {
    const input = field(), text = `Message ${name}`;
    if (!direct || !input || input.placeholder === text) return;
    plain = input.placeholder;
    input.placeholder = text;
  };
  const follow = new MutationObserver(address);
  const paint = () => {
    for (const row of list.querySelectorAll('.bubble-row[data-public-id]')) {
      const label = row.querySelector(':scope > .outside-unread');
      if (!unread.has(row.dataset.publicId)) label?.remove();
      else if (!label) row.append(Object.assign(document.createElement('p'), { className: 'outside-unread', textContent: 'Not read yet' }));
    }
  };
  const hold = (next) => {
    if (next === held) return;
    held = next;
    card?.remove();
    card = null;
    // Nothing is read while it is held; the card says so instead.
    if (line) line.hidden = Boolean(held);
    if (!held) return;
    card = continueCard({ name, sessionId, held, request, refresh });
    band.append(card);
  };
  return {
    /** Whether Stop reaches the outside agent, and so all its chats. */
    active: () => Boolean(name),
    update(data) {
      const agent = data.outside && data.session?.outside_agent;
      if (!agent) return;
      if (!name) {
        styles();
        name = agent.name || 'the agent connection';
        direct = agent.way === 'mcp_tools';
        if (direct) {
          line = Object.assign(document.createElement('p'), { className: 'outside-line', textContent: `${name} reads this with its next step.` });
          band.append(line);
          follow.observe(composer, { childList: true, subtree: true });
          address();
          // Its questions and calls belong to no message (transcript/placement.js, elements/index.js).
          list.dataset.direct = 'true';
          placePanels?.();
        }
      }
      unread = new Set(data.outside.unread || []);
      paint();
      hold(canControl() ? data.outside.held || '' : '');
    },
    paint,
    destroy() {
      follow.disconnect();
      delete list.dataset.direct;
      card?.remove();
      line?.remove();
      if (plain !== null && field()) field().placeholder = plain;
    },
  };
}
