// Back to the website: somebody joined a chat by a link made in a website's chat and goes on there
// (docs/shared-conversations.md, "Back to the website"). This browser keeps which chat it was, on the
// app's own address, so the website never learns it; the Connect window tells the website's chat.

const KEPT = 'v3-website-return';
const LASTS_MS = 60 * 60 * 1000;
/** Ends the return page's address: the website's loader opens the chat with its Connect card. */
export const MARK = '#chat-connect';

/** Keeps the chat `user` goes on with in `agent`'s chat on `origin`. */
export function keepReturn({ user, agent, origin, session }) {
  try { localStorage.setItem(KEPT, JSON.stringify({ user, agent, origin, session, at: Date.now() })); } catch { /* the website then opens their usual chat */ }
}

/** The chat kept within the last hour for this person, agent and website, or ''. */
export function keptReturn({ user, agent, origin }) {
  try {
    const kept = JSON.parse(localStorage.getItem(KEPT) || 'null');
    const age = Date.now() - kept?.at;
    return kept && user && kept.user === user && kept.agent === agent && kept.origin === origin
      && age >= 0 && age < LASTS_MS && typeof kept.session === 'string' ? kept.session : '';
  } catch { return ''; }
}
