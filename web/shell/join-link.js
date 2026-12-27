// An invitation link, /app#/join/<token> (or the older /app?chat_invite=<token>). The token leaves
// the address at once, before anything else runs, so it stays in no history entry; this tab keeps it
// until the person joined, said no or the link is dead, so a reload or a sign-in on the way keeps it.

import { legacyRoute } from './legacy-url.js';

const KEPT = 'v3-join';
const JOIN = /^#\/join(?:\/([^/?#]*))?$/;

/** The invitation's token when the address is a join link ('' when none is kept), else null. */
export function takeInvitation() {
  const url = new URL(window.location.href);
  const named = JOIN.exec(legacyRoute(url)?.hash || url.hash);
  if (!named) return null;
  let token = '';
  try { token = decodeURIComponent(named[1] || ''); } catch { /* a broken link is a dead one */ }
  try {
    if (named[1]) sessionStorage.setItem(KEPT, token);
    else token = sessionStorage.getItem(KEPT) || '';
  } catch { /* without storage a reload loses the invitation */ }
  url.searchParams.delete('chat_invite');
  url.hash = '#/join';
  history.replaceState(history.state, '', url.pathname + url.search + url.hash);
  return token;
}

/** Drops the kept invitation. */
export function forgetInvitation() {
  try { sessionStorage.removeItem(KEPT); } catch { /* nothing was kept */ }
}

/** A join link pasted into the open app starts the page again, on the join page. */
export function watchJoinLinks() {
  window.addEventListener('hashchange', (event) => {
    if (takeInvitation() === null) return;
    event.stopImmediatePropagation();
    window.location.reload();
  });
}
