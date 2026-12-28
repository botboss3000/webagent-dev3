// The card the chat's owner sees when the agent suggests asking a person (staff-notices.js), on its
// own so the landing page shows the same card (web/landing/guard-cards.js). The reason is set as text.

import { createChatAction } from '../core/chat-action-panel.js';

/** A card above the composer that is its text and its buttons: the title is only spoken. */
export function staffCard({ title, message, more = '', actions }) {
  let body = null;
  if (more) { body = document.createElement('p'); body.className = 'chat-action-message'; body.textContent = more; }
  const element = createChatAction({ title, message, body, actions });
  element.querySelector('.chat-action-heading').remove();
  element.classList.add('staff-card');
  return element;
}

/** "Ask a person for help": `answer(true)` for Ask for help, `answer(false)` for Not now. */
export function helpAskCard({ agent, reason, answer }) {
  return staffCard({
    title: 'Ask a person for help',
    message: `${agent} suggests asking a person for help. This opens the chat to the team behind ${agent} until the request is closed.`,
    more: reason ? `Reason: ${reason}` : '',
    actions: [{ label: 'Not now', kind: 'neutral', run: () => answer(false) }, { label: 'Ask for help', kind: 'approve', run: () => answer(true) }],
  });
}
