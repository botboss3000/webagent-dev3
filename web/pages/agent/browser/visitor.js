// What the browser keeps on this device for a visitor, somebody without an account (docs/browser-visitors.md):
// it goes as soon as anybody else, or nobody, uses the chat here. An account made out of the visitor's
// begins with an empty browser too.
import { forgetAll } from './store.js';

const VISITOR = 'visitor:';
/** Set while something of a visitor may be kept, so that nothing has to be looked up for everybody else. */
const MARK = 'agent-browser-visitor';
const NEWS = 'agent-browser-visitors';
const mark = (set) => { try { if (set) localStorage.setItem(MARK, set); return localStorage.getItem(MARK); } catch { return 'unknown'; } };

/** Whose browser it is, as everything kept on this device is named: `guest` tells that it is a visitor. */
export const keptAs = (userId, guest) => (guest ? VISITOR : '') + userId;

/** The visitor the other windows of this device last heard of; '' for none, null when nothing was heard. */
let present = null;
const news = typeof BroadcastChannel === 'function' ? new BroadcastChannel(NEWS) : null;
news?.addEventListener('message', ({ data }) => { present = String(data); });
news?.unref?.();

/** Whether something named `id` (store.js) may still be kept: not for a visitor who left in another window. */
export const mayKeep = (id) => present === null || !id.startsWith(`["${VISITOR}`) || id.startsWith(JSON.stringify([present]).slice(0, -1) + ',');

/** `who` (keptAs, '' for nobody) uses the chat here now: what is kept for any other visitor is forgotten. */
export async function nowHere(who) {
  const visitor = who.startsWith(VISITOR) ? who : '';
  const last = mark(visitor);
  if (!last && !visitor) return;
  present = visitor;
  news?.postMessage(visitor);
  await forgetAll(`["${VISITOR}`, Infinity, (id) => !visitor || !id.startsWith(JSON.stringify([visitor]).slice(0, -1) + ','));
  if (!visitor) try { localStorage.removeItem(MARK); } catch { /* nothing is kept here */ }
}
