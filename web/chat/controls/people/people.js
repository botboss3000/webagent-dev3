// People: opens the panel with the people in the open chat and carries the number of their
// messages this reader has not seen. Hidden while the chat is only its owner's
// (web/chat/sharing/people-state.js).

import { icon } from '../../../components/icon/icon.js';
import { requestTouchVibration } from '../../../components/vibrate/vibrate.js';
import { openPeoplePanel } from '../../sharing/open-panels.js';

const NAME = 'People in this chat';

export function create() {
  const button = document.createElement('button');
  button.type = 'button';
  button.className = 'chat-head-btn chat-people';
  button.title = NAME;
  button.hidden = true;
  button.setAttribute('aria-label', NAME);
  button.setAttribute('aria-haspopup', 'dialog');
  button.setAttribute('aria-expanded', 'false');
  button.innerHTML = icon('users', 18);
  const badge = document.createElement('span');
  badge.className = 'chat-people-badge';
  badge.hidden = true;
  badge.setAttribute('aria-hidden', 'true');
  button.append(badge);
  button.showSharing = ({ people, unread }) => {
    button.hidden = !people;
    badge.hidden = !unread;
    badge.textContent = unread > 99 ? '99+' : String(unread);
    button.setAttribute('aria-label', unread ? `${NAME}, ${unread} unread` : NAME);
  };
  button.addEventListener('click', (event) => {
    requestTouchVibration(event);
    openPeoplePanel(button);
  });
  return button;
}
