// Stop: the square, or an outlined octagon (controls.stop.icon "octagon"). Shown only while the
// session is live (.session-live, composer-above.css).

import { icon } from '../../../components/icon/icon.js';

export function create(settings = {}) {
  const button = document.createElement('button');
  button.type = 'button';
  button.className = 'composer-btn composer-btn-stop';
  button.setAttribute('aria-label', 'Stop');
  button.title = 'Stop';
  button.innerHTML = icon(settings.icon === 'octagon' ? 'octagon' : 'square', 18);
  return button;
}
