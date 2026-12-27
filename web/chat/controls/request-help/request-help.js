// Request help: asks a person from the agent's staff to join the open chat, and says how the open
// request stands. Hidden unless this reader may ask or a request is open
// (web/chat/sharing/people-state.js). On a narrow screen only its icon shows (header.css).

import { icon } from '../../../components/icon/icon.js';
import { requestTouchVibration } from '../../../components/vibrate/vibrate.js';
import { openHelpPanel } from '../../sharing/open-panels.js';

const LABELS = { ask: 'Request help', asked: 'Help asked', joined: 'Staff joined' };

export function create() {
  const button = document.createElement('button');
  button.type = 'button';
  button.className = 'chat-head-btn chat-request-help';
  button.hidden = true;
  button.setAttribute('aria-haspopup', 'dialog');
  button.setAttribute('aria-expanded', 'false');
  button.innerHTML = icon('life-buoy', 18);
  const label = document.createElement('span');
  label.className = 'chat-request-help-label';
  button.append(label);
  button.showSharing = ({ help }) => {
    const text = LABELS[help] || LABELS.ask;
    button.hidden = !LABELS[help];
    button.title = text;
    button.setAttribute('aria-label', text);
    label.textContent = text;
  };
  button.showSharing({});
  button.addEventListener('click', (event) => {
    requestTouchVibration(event);
    openHelpPanel(button);
  });
  return button;
}
