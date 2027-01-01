// A message that arrives while the app is open: a user hears from the team, in a conversation or an announcement, an
// administrator from a user. Each shows once per browser as a pop-up (pops/pops.js), and not while
// its conversation is on screen. notification-count.js calls it with every read of the counts.
import { popMessage } from './pops/pops.js';

const TYPES = { team: 'team', announcements: 'announce', messages: 'message' };
const KEY = 'webagent.messages.shown.';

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

/** Could not be shown: new again at the next read. */
function forget(person, list, number) {
  try { localStorage.setItem(KEY + list + '.' + person.user_id, String(number - 1)); } catch { /* Not remembered either. */ }
}

/** `counts` as GET /notifications/counts answers. One pop-up for each read: what else is new shows with a later one. */
export function newMessage(person, counts) {
  for (const [list, title, page] of [['team', 'Message for the team', '#/admin/messages/'], ['announcements', 'Announcement', '#/notifications/announcement-'], ['messages', 'New message', '#/notifications/']]) {
    const newest = counts[list]?.newest;
    if (!newest || !firstTime(person, list, newest.number)) continue;
    const href = page + (newest.conversation ?? newest.number);
    // Open pages read their lists and the open conversation again.
    window.dispatchEvent(new CustomEvent('v3-messages-changed'));
    if (window.location.hash === href && !document.hidden) continue;
    void popMessage({ type: TYPES[list], title, text: newest.subject, href }).then((decided) => { if (!decided) forget(person, list, newest.number); });
    return;
  }
}
