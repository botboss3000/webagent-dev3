// The short pop-up when a message arrives while the app is open: a user hears from the team, in a conversation or an announcement, an
// administrator from a user. Each message shows once per browser, for a few seconds, and not while
// its conversation is on screen; a tap opens it. notification-count.js calls it with every read of
// the counts.
import { icon } from '../components/icon/icon.js';

const KEY = 'webagent.messages.shown.';
const SHOWN_MS = 8000;

let popup = null;
let timer = 0;

function hide() {
  clearTimeout(timer);
  popup?.remove();
  popup = null;
}

function show(title, message, href) {
  hide();
  popup = document.createElement('div');
  popup.className = 'message-popup';
  popup.setAttribute('role', 'status');
  const open = document.createElement('button');
  open.type = 'button';
  open.className = 'message-popup-open';
  const heading = document.createElement('strong');
  heading.textContent = title;
  const subject = document.createElement('span');
  subject.textContent = message.subject;
  open.append(heading, subject);
  open.addEventListener('click', () => { hide(); window.location.hash = href; });
  const close = document.createElement('button');
  close.type = 'button';
  close.className = 'btn btn-quiet btn-icon';
  close.setAttribute('aria-label', 'Dismiss');
  close.innerHTML = icon('close', 16);
  close.addEventListener('click', hide);
  popup.append(open, close);
  document.body.append(popup);
  timer = setTimeout(hide, SHOWN_MS);
}

/** Whether message `number` of `list` ('messages', 'announcements' or 'team') is new to this browser; remembers it. */
function firstTime(person, list, number) {
  const key = KEY + list + '.' + person.user_id;
  try {
    if (Number(localStorage.getItem(key)) >= number) return false;
    localStorage.setItem(key, String(number));
    return true;
  } catch {
    // Nothing can be remembered here: the number in the menu has to do.
    return false;
  }
}

/** `counts` as GET /notifications/counts answers. One pop-up for each read: what else is new shows with a later one. */
export function newMessage(person, counts) {
  for (const [list, title, page] of [['team', 'Message for the team', '#/admin/messages/'], ['announcements', 'Announcement', '#/notifications/announcement-'], ['messages', 'New message', '#/notifications/']]) {
    const newest = counts[list]?.newest;
    if (!newest || !firstTime(person, list, newest.number)) continue;
    const href = page + (newest.conversation ?? newest.number);
    // Open pages read their lists and the open conversation again.
    window.dispatchEvent(new CustomEvent('v3-messages-changed'));
    if (window.location.hash !== href || document.hidden) { show(title, newest, href); return; }
  }
}
