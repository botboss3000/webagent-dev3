// Chat page: the destination of the phone header's chat icon. It mounts the ported
// chat shell — panel frame with an empty header, transcript and footer. The page frame paints
// from the shell's surface block, which mountChat resolves for the mount's profile and agent.
// The shell keeps this mount between visits, so the chat icon returns to the chat last open
// instead of reopening the Main Chat; a session picked in the list attaches to the same mount.

import { mountChat } from '../../chat/chat.js';
import { api } from '../../shell/api.js';
import { openRoute, sessionInAddress } from '../../shell/agent-address.js';
import { openRefused } from '../../shell/open-chat.js';

export const meta = {
  title: 'Chat',
  note: '',
};

export async function start(host) {
  const page = document.createElement('div');
  page.className = 'chat-page';
  host.append(page);
  window.addEventListener('hashchange', () => {
    if (openRoute().startsWith('/chat') && window.__webagentOpenSession) void openRequested(page);
  });
  // The shell reads the conversation of a chat's address. One beside another page (?session_id=) is read here, when a
  // phone first opens the chat; otherwise its newest chat would open (#935).
  window.__webagentOpenSession ||= sessionInAddress(window.location.href) || null;
  // An agent's address (/agent/<name>, read by shell.js) opens that agent's chat.
  await mountChat(page, 'mobile', window.__webagentChatAgent || undefined);
}

/* The session list asked for a session after the first mount: attach it, or remount for its agent. */
async function openRequested(page) {
  const id = window.__webagentOpenSession;
  window.__webagentOpenSession = null;
  if (id === page.dataset.session) return;
  try {
    const data = await api('/sessions/' + encodeURIComponent(id) + '?view=summary');
    const row = { ...(data.session || {}), id };
    if (row.agent_id && row.agent_id !== (page.dataset.chatAgent || 'shared_default')) {
      await mountChat(page, 'mobile', row.agent_id, null, row);
    } else {
      page.attachChat?.(row);
    }
  } catch (error) {
    // A deleted chat, or another account's, says so; staff may be asked to join (shell/open-chat.js).
    if (error.status === 403 || error.status === 404) await openRefused(page, id);
    else console.warn('chat: the chosen session could not open', error);
  }
}
