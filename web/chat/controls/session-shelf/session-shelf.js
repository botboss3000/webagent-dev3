// Session shelf: the compact header control for simpler headers, a three-line button that opens
// the session shelf as the session title does, without naming the session.

import { icon } from '../../../components/icon/icon.js';

export function create() {
  const button = document.createElement('button');
  button.type = 'button';
  button.className = 'chat-head-btn chat-session-shelf';
  button.title = 'Sessions';
  button.setAttribute('aria-label', 'Sessions');
  button.setAttribute('aria-haspopup', 'dialog');
  button.innerHTML = icon('menu', 18);
  button.addEventListener('click', () => button.dispatchEvent(new CustomEvent('chat:session-shelf', { bubbles: true })));
  return button;
}
