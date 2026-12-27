// Leaving a chat somebody else shared: from the People panel, a session's menu in the shelf and the
// chat's header, and the All sessions page. The server ends the access; this browser then drops its
// saved copy, empties a chat still showing it and opens All sessions, which says so (pages/sessions).

import { api } from '../../shell/api.js';
import { confirmDialog } from '../../components/confirm-dialog/confirm-dialog.js';
import { forgetConversation } from '../core/conversation-cache.js';

/** Asks, then leaves the chat `id`. Resolves false when the person stays; throws when it failed. */
export async function leaveChat(id) {
  if (!await confirmDialog({ title: 'Leave this chat?', text: 'You lose access and your unfinished requests stop. You need a link to come back.', approveLabel: 'Leave', danger: true })) return false;
  const me = await api('/auth/me');
  const user = me.user_id || me.user;
  await api(`/sessions/${encodeURIComponent(id)}/people/${encodeURIComponent(user)}`, 'DELETE');
  await forgetConversation(user, id).catch(() => {});
  for (const host of document.querySelectorAll('[data-chat-mount]')) if (host.dataset.session === id) await host.attachChat?.(null);
  // Read by the All sessions page now, or when it opens.
  window.__webagentLeftChat = true;
  window.location.hash = '#/sessions';
  window.dispatchEvent(new CustomEvent('v3-chat-left'));
  return true;
}
