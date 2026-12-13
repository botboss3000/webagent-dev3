// Send: the right-pointing triangle, or the paper plane (controls.send.icon "plane"). The
// emphatic action; composer.js swaps the icon for a word when controls.send.content is "text".

import { icon } from '../../../components/icon/icon.js';

export function create(settings = {}) {
  const button = document.createElement('button');
  button.type = 'button';
  button.className = 'composer-btn composer-btn-send';
  button.setAttribute('aria-label', 'Send');
  button.title = 'Send';
  button.innerHTML = icon(settings.icon === 'plane' ? 'plane' : 'send', 18);
  return button;
}
