// New session: starts a chat with the open chat's agent, for layouts without the session list.

import { icon } from '../../../components/icon/icon.js';

export function create() {
  const button = document.createElement('button');
  button.type = 'button';
  button.className = 'chat-head-btn composer-btn chat-new-session';
  button.title = 'New session';
  button.setAttribute('aria-label', 'New session');
  button.innerHTML = icon('plus', 18);
  button.addEventListener('click', () => button.dispatchEvent(new CustomEvent('chat:new-session', { bubbles: true })));
  return button;
}
