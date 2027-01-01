// What this tab remembers of a purchase while the person is on the payment page: the balance
// before it and the chat to go back to. The payment page returns to Manage account with
// `billing=done` after a payment and with nothing when the person turned back; "Add credit" in a
// chat opens the same page with `billing=buy`.
import { sessionInAddress } from '../../shell/agent-address.js';

const KEY = 'plan-payment';
// An older note belongs to a payment page that has expired.
const KEPT = 3600;
const now = () => Math.floor(Date.now() / 1000);
const ID = /^[A-Za-z0-9-]{1,64}$/;

/** Where the Plan row of Manage account opens by itself, keeping the chat it was asked from. */
export function planAddress() {
  const chat = openChat();
  return '/app?tab=account&billing=buy' + (chat ? '&session_id=' + chat : '');
}

function openChat() {
  const chat = sessionInAddress(location.href);
  return ID.test(chat) ? chat : '';
}

function read(user) {
  try {
    const note = JSON.parse(sessionStorage.getItem(KEY));
    return note?.user === user && now() - note.at < KEPT ? note : null;
  } catch { return null; }
}
function write(note) {
  try { sessionStorage.setItem(KEY, JSON.stringify(note)); } catch { /* No way back is offered then. */ }
}
export function forgetPayment() { try { sessionStorage.removeItem(KEY); } catch { /* Nothing was kept. */ } }

/** Before leaving for a payment page (`offer`) or the billing details (no offer). */
export function rememberPayment(user, offer, own) {
  write({ user, kind: offer?.kind || 'details', before: figures(own), chat: openChat(), at: now() });
}

/** Reads and clears the page's `billing` mark: whether the Plan row has to open by itself. */
export function takePlanReturn(user) {
  const url = new URL(location.href), mark = url.searchParams.get('billing');
  if (mark !== null) {
    url.searchParams.delete('billing');
    history.replaceState(history.state, '', url.pathname + url.search + url.hash);
  }
  const note = read(user);
  // Without a note (another tab, a cleared browser) the balance before the payment is not known.
  if (mark === 'done') write(note ? { ...note, paid: now() } : { user, kind: 'unknown', chat: '', at: now(), paid: now() });
  return mark !== null || Boolean(note);
}

export const paymentNote = read;

/** The figures a purchase changes. */
function figures({ plan, billing }) {
  const summary = billing?.summary || {}, bought = ['paid', 'oneoff'].includes(summary.source);
  return { balance: (summary.credit_cents || 0) - (summary.owed_cents || 0), until: bought && plan.tier !== 'free' ? summary.period_ends || 1 : 0 };
}

/** Whether what was bought shows in the figures read now. */
export function arrived(note, own) {
  if (!note.before) return false;
  const after = figures(own);
  return note.kind === 'plus' ? after.until > note.before.until : after.balance > note.before.balance;
}
