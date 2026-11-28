// Dictate: the lucide microphone. The open session's dictation (chat/session/dictation.js)
// handles its presses and marks it recording or transcribing.

import { icon } from '../../../components/icon/icon.js';

export function create() {
  const button = document.createElement('button');
  button.type = 'button';
  button.className = 'composer-btn composer-btn-mic';
  button.setAttribute('aria-label', 'Dictate');
  button.title = 'Dictate';
  button.innerHTML = icon('mic', 18);
  return button;
}
