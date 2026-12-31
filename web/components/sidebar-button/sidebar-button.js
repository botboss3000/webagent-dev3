// Sidebar button: the shared button for "open the sidebar" (a round Button, button.css). It never touches the
// sidebar itself — it emits shell:sidebar on the document, and the host that owns the
// sidebar decides what that means (shelf on a phone, expanded rail on a desktop).

import { icon } from '../icon/icon.js';

export function createSidebarButton({ label = 'Menu', iconName = 'sidebar', size = 18 } = {}) {
  const button = document.createElement('button');
  button.type = 'button';
  button.className = 'btn btn-quiet btn-icon sidebar-button';
  button.setAttribute('aria-label', label);
  button.title = label;
  button.setAttribute('aria-controls', 'sidebar');
  button.setAttribute('aria-expanded', 'false');
  button.innerHTML = icon(iconName, size);
  // Shown while something unread waits (shell.css, notification-count.js).
  const dot = document.createElement('span');
  dot.className = 'sidebar-button-dot';
  dot.setAttribute('aria-hidden', 'true');
  button.append(dot);

  button.addEventListener('click', () => {
    document.dispatchEvent(new CustomEvent('shell:sidebar', { bubbles: true }));
  });

  return button;
}
