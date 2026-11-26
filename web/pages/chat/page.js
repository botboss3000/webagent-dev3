// Chat page: the destination of the phone header's chat icon. It mounts the ported
// chat shell — panel frame with an empty header, transcript and footer.

import { mountChat } from '../../chat/chat.js';
import { paintSurface } from '../../components/appearance/appearance.js';

const SHELL_CONFIG = '/config/web/chat/chat-shell.json';

export const meta = {
  title: 'Chat',
  note: '',
};

/* The page frame paints from the same shell surface block the desktop column uses. */
async function paintPage(page) {
  try {
    const response = await fetch(SHELL_CONFIG, { headers: { accept: 'application/json' } });
    if (!response.ok) return;
    const config = await response.json();
    const surface = { ...(config.common?.surface || {}), ...(config.mobile?.surface || {}) };
    await paintSurface(page, surface);
  } catch {
    // Without the config the page keeps its token styling.
  }
}

export async function render(host) {
  const page = document.createElement('div');
  page.className = 'chat-page';
  host.append(page);
  await paintPage(page);
  await mountChat(page, 'mobile');
}
