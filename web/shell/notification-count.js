// What waits on the Notifications page, shown beside its sidebar link on every page: a number for
// what concerns this person (what their agents did and they have not seen, their unread notifications, messages and announcements from the team, the people asking
// them for help and, for administrators, conversations waiting for the team) and, for
// administrators, a dot for unread security alerts. A phone hides the sidebar, so a number
// also puts a dot on the button that opens it. Read again each minute while the app is on screen,
// and at once after the page marked something read.
import { causedHere } from '../push/caused.js';
import { newMessage } from './message-popup.js';

const EVERY_MS = 60000;
const LINK = '#sidebar-pins .nav-item[data-href="#/notifications"]';

let person = null;
let number = 0;
let alerts = false;
let timer = 0;
// Only the newest read counts: a slow older answer must not bring a cleared number back.
let turn = 0;

function mark(className, text = '') {
  const node = document.createElement('span');
  node.className = className;
  node.setAttribute('aria-hidden', 'true');
  node.textContent = text;
  return node;
}

/** Draws the last known counts; the shell calls it each time it redraws the sidebar. */
export function paintNotificationCount() {
  document.body.classList.toggle('has-unread', number > 0);
  const link = document.querySelector(LINK);
  if (!link) return;
  for (const old of link.querySelectorAll('.nav-unread, .nav-dot')) old.remove();
  const parts = ['Notifications'];
  if (number) {
    link.append(mark('nav-unread', number > 99 ? '99+' : String(number)));
    parts.push(`${number} unread`);
  }
  if (alerts) {
    link.append(mark('nav-dot'));
    parts.push('unread administrator alerts');
  }
  link.title = parts.join(', ');
  link.setAttribute('aria-label', link.title);
}

async function read() {
  const mine = ++turn;
  try {
    const response = await fetch('/api/v3/notifications/counts', { credentials: 'same-origin', cache: 'no-store' });
    if (!response.ok) return;
    const counts = await response.json();
    if (mine !== turn) return;
    // An entry this browser caused is not news here (web/push/caused.js).
    const caused = causedHere(person);
    number = counts.notices.filter((id) => !caused.has(id)).length + (counts.agents || 0) + counts.help
      + counts.messages.count + counts.announcements.count + (counts.team?.count || 0);
    alerts = counts.alerts;
    paintNotificationCount();
    newMessage(person, counts);
  } catch {
    // The last known counts stay until the next read.
  }
}

const readShown = () => { if (!document.hidden) void read(); };

/** Starts counting for the signed-in person; called again when a visitor becomes a guest. */
export function startNotificationCount(me) {
  if (!me?.csrf_token) return;
  person = me;
  if (!timer) {
    timer = setInterval(readShown, EVERY_MS);
    document.addEventListener('visibilitychange', readShown);
    window.addEventListener('v3-notices-changed', () => void read());
    window.addEventListener('v3-notices-read', () => void read());
  }
  void read();
}
