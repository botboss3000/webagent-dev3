// Leaving a chat somebody else shared: from the People panel, a session's menu in the shelf and the
// chat's header, and the All sessions page. The server ends the access; this browser then drops its
// saved copy, empties a chat still showing it and opens All sessions, which says so (pages/sessions).
// A website's chat has no such page and its own sign-in: it passes `{ request, me, after }`, and `after` opens another chat.

import { api } from '../../shell/api.js';
import { backSettled } from '../../shell/history-back.js';
import { confirmDialog } from '../../components/confirm-dialog/confirm-dialog.js';
import { readerIsStaff } from './help.js';
import { forgetConversation } from '../core/conversation-cache.js';

/** What leaving means here: staff may come back by themselves, others need a link. */
function warning(sharing) {
  if (!readerIsStaff(sharing)) return 'You lose access and your unfinished requests stop. You need a link to come back.';
  return sharing.staff?.private === true ? 'If nobody else from the team is here, the help request closes and the chat becomes private again.'
    : 'You can join again from the Members page.';
}

/** Asks, then leaves the chat `id`; the question takes the look of `from`, where it was asked. Resolves false when the person stays; throws when it failed. */
export async function leaveChat(id, from = null, { request = api, me = null, after = null } = {}) {
  const sharing = await request(`/sessions/${encodeURIComponent(id)}/sharing`).catch(() => null);
  if (!await confirmDialog({ title: 'Leave this chat?', text: warning(sharing), approveLabel: 'Leave', danger: true, from })) return false;
  const person = me || await request('/auth/me');
  const user = person.user_id || person.user;
  await request(`/sessions/${encodeURIComponent(id)}/people/${encodeURIComponent(user)}`, 'DELETE');
  await forgetConversation(user, id).catch(() => {});
  if (after) { await after(); return true; }
  for (const host of document.querySelectorAll('[data-chat-mount]')) if (host.dataset.session === id) await host.attachChat?.(null);
  // The People panel closed with the chat; its history step back must not undo the page change below.
  await backSettled();
  // Read by the All sessions page now, or when it opens.
  window.__webagentLeftChat = true;
  window.location.hash = '#/sessions';
  window.dispatchEvent(new CustomEvent('v3-chat-left'));
  return true;
}
