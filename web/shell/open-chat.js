// Opening one chat from anywhere in the app: the All sessions page and a notification tap
// (web/push/device.js). Moved out of web/pages/sessions/page.js with four repairs
// (docs/push-notifications.md, "Opening the right chat"):
//   1. a phone already on the chat page opens it there (no hashchange would);
//   2. a hidden chat column on a computer shows for this visit (the remembered choice stays);
//   3. a deleted chat, or another account's, says so instead of opening something else;
//   4. (web/chat/chat.js, web/chat/session/session.js) a signed-out visitor keeps the link.
// Staff of the chat's agent who may join it are asked first: opening a link joins nothing by itself.

import { api } from './api.js';
import { confirmDialog } from '../components/confirm-dialog/confirm-dialog.js';

export const UNAVAILABLE = 'This chat isn\u2019t available. It was deleted or belongs to another account.';

/** The chat's row, or null when it was deleted or belongs to another account. */
async function chatRow(id) {
  try {
    const data = await api('/sessions/' + encodeURIComponent(id) + '?view=summary');
    return { ...(data.session || {}), id };
  } catch (error) {
    if (error.status === 403 || error.status === 404) return null;
    throw error;
  }
}

/** Say on `host`'s chat why the chat asked for did not open: an empty chat, one status line. */
async function showRefusal(host, text = UNAVAILABLE) {
  await host?.attachChat?.(null);
  host?.querySelector('#chat-messages')?.showStatus?.(text);
}

/** The address bar names the chat `host` shows, not the refused one, so a reload asks nothing. */
function restoreAddress(host, refused) {
  const url = new URL(window.location.href);
  if (url.searchParams.get('session_id') !== refused) return;
  if (host.dataset.session) url.searchParams.set('session_id', host.dataset.session);
  else url.searchParams.delete('session_id');
  history.replaceState(history.state, '', url.pathname + url.search + url.hash);
}

/**
 * The chat `id` refused this reader. Staff who may join it are asked, and their yes joins and opens
 * it in `host`; their no leaves everything as it was. Everybody else reads that it is not available.
 */
export async function openRefused(host, id) {
  const path = '/sessions/' + encodeURIComponent(id) + '/join';
  const offer = await api(path).catch(() => null);
  if (!offer?.agent) return showRefusal(host);
  const person = offer.person || 'Someone';
  const taken = offer.request?.status === 'taken' ? `${person}'s request was already taken. You can still join.\n\n` : '';
  if (!await confirmDialog({ title: `Join ${person}'s chat with ${offer.agent.name}?`,
    text: taken + 'Everyone in the chat will see that you joined.', approveLabel: 'Join chat', cancelLabel: 'Not now' })) {
    restoreAddress(host, id);
    if (!host.dataset.session) await host.attachChat?.(null);
    return undefined;
  }
  try { await api(path, 'POST', {}); } catch (error) {
    return showRefusal(host, error.status === 404 ? UNAVAILABLE : `You could not join this chat. ${error.message}`);
  }
  const row = await chatRow(id);
  return row ? host.openSession(row) : showRefusal(host);
}

/**
 * Open a session without reloading the app. The chat column mounts it in place (another agent's
 * session remounts that agent's chat); a phone has no column, so its chat page opens the session.
 */
export async function openInChat(id) {
  const panel = document.getElementById('chat-panel');
  if (window.matchMedia('(max-width: 800px)').matches || typeof panel?.openSession !== 'function') {
    const page = document.querySelector('.chat-page');
    if (window.location.hash.startsWith('#/chat') && typeof page?.openSession === 'function') {
      const row = await chatRow(id);
      return row ? page.openSession(row) : openRefused(page, id);
    }
    window.__webagentOpenSession = id;
    // The address bar carries the open chat from the tap on, so a reload keeps it.
    try {
      const url = new URL(window.location.href);
      url.searchParams.set('session_id', id);
      history.replaceState(history.state, '', url.pathname + url.search + url.hash);
    } catch { /* The chat still opens; its attach writes the same parameter. */ }
    window.location.hash = '#/chat';
    return;
  }
  document.body.classList.remove('chat-hidden');
  // Only the row: the chat panel reads the history itself when it attaches.
  const row = await chatRow(id);
  return row ? panel.openSession(row) : openRefused(panel, id);
}
