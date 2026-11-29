// More: the header control that opens the session details shelf (chat/session/details.js):
// the open session's sub-agents, tasks, builds, artifacts, actions and Main Notes.

import { icon } from '../../../components/icon/icon.js';

const CSS = new URL('./more.css', import.meta.url).href;

export function create() {
  if (!document.querySelector(`link[href="${CSS}"]`)) document.head.append(Object.assign(document.createElement('link'), { rel: 'stylesheet', href: CSS }));
  const button = document.createElement('button');
  button.type = 'button';
  button.className = 'chat-more-button';
  button.setAttribute('aria-label', 'Session details');
  button.title = 'Session details';
  button.setAttribute('aria-haspopup', 'dialog');
  button.setAttribute('aria-expanded', 'false');
  button.innerHTML = icon('ellipsis', 18);
  button.addEventListener('click', () => {
    button.dispatchEvent(new CustomEvent('chat:details-shelf', { bubbles: true }));
  });
  return button;
}
