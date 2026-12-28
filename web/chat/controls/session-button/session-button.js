// Session button: the compact header control for simpler headers, a three-line button that opens
// the session shelf as the session title does, without naming the session. The old id
// `session-shelf` maps here too, so a saved overlay that still names it keeps its button.

import { icon } from '../../../components/icon/icon.js';

export function create() {
  const button = document.createElement('button');
  button.type = 'button';
  button.className = 'chat-head-btn chat-session-button';
  button.title = 'Sessions';
  button.setAttribute('aria-label', 'Sessions');
  button.setAttribute('aria-haspopup', 'dialog');
  button.innerHTML = icon('menu', 18);
  button.addEventListener('click', () => button.dispatchEvent(new CustomEvent('chat:session-shelf', { bubbles: true })));
  return button;
}
