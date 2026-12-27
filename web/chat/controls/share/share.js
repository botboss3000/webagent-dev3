// Share: opens the panel that makes links to the open chat. Hidden unless this reader may invite
// (web/chat/sharing/people-state.js).

import { icon } from '../../../components/icon/icon.js';
import { requestTouchVibration } from '../../../components/vibrate/vibrate.js';
import { openSharePanel } from '../../sharing/open-panels.js';

export function create() {
  const button = document.createElement('button');
  button.type = 'button';
  button.className = 'chat-head-btn chat-share';
  button.title = 'Share this chat';
  button.hidden = true;
  button.setAttribute('aria-label', 'Share this chat');
  button.setAttribute('aria-haspopup', 'dialog');
  button.setAttribute('aria-expanded', 'false');
  button.innerHTML = icon('share-2', 18);
  button.showSharing = ({ share }) => { button.hidden = !share; };
  button.addEventListener('click', (event) => {
    requestTouchVibration(event);
    openSharePanel(button);
  });
  return button;
}
