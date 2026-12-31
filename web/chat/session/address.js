// The open conversation in the address bar, so a reload restores it. This writes ?session_id=; the shell then
// shows the agent's own address for it (shell/agent-address.js). The website widget has no address bar of its own.

import { agentChatPath, readAgentPath } from '../../shell/agent-address.js';

/** `id` is the conversation `host` shows, or empty for a new one. */
export function showSession(host, id) {
  if (window.self !== window.top || host.dataset.chatPreview || host.dataset.chatSecondary) return;
  // A signed-out visitor keeps the link, so signing in opens it (shell/open-chat.js, repair 4).
  if (!id && window.__webagentSignedOut) return;
  try {
    const url = new URL(window.location.href);
    const path = readAgentPath(url.pathname);
    if (path?.session) url.pathname = agentChatPath(path.name);
    if (id) url.searchParams.set('session_id', id);
    else url.searchParams.delete('session_id');
    window.history.replaceState(window.history.state, '', url.pathname + url.search + url.hash);
    window.dispatchEvent(new CustomEvent('v3:chat-address'));
  } catch { /* The chat works without its address. */ }
}
