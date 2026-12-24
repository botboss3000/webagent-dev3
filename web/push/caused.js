'use strict';
// Notifications page entries this browser caused. Turning notifications on adds an entry on the
// person's Notifications page ("Notifications were turned on for Chrome on Android."), so the
// person's other devices show who turned what on. In the browser that did it, the entry does
// not count as unread (docs/push-notifications.md). Kept per person in localStorage.

const KEY = 'webagent.push.caused.';
// Ids kept per person.
const KEEP = 20;
// Looks for the new entry, which the server writes just after answering the turn-on.
const TRIES = 4;
const APART_MS = 500;

const userOf = (person) => String(person?.user_id || person?.user || '');

function read(person) {
  try {
    const ids = JSON.parse(localStorage.getItem(KEY + userOf(person)) || '[]');
    return Array.isArray(ids) ? ids.filter(Number.isInteger) : [];
  } catch {
    return [];
  }
}

/** The ids of the Notifications page entries this browser caused for `person`. */
export function causedHere(person) {
  return new Set(read(person));
}

/** The newest entry id, read before turning notifications on; null when it cannot be read. */
export async function newestEntry(request) {
  try {
    const page = await request('/notices');
    return Math.max(0, ...(page.notices || []).map((notice) => notice.id));
  } catch {
    return null;
  }
}

/** After this browser turned notifications on: remember the one new device entry above `before`. */
export async function noteCaused(person, request, before) {
  for (let attempt = 0; attempt < TRIES; attempt += 1) {
    const page = await request('/notices').catch(() => null);
    const entry = (page?.notices || [])
      .filter((notice) => notice.kind === 'device' && notice.id > before && notice.read_at === null)
      .sort((a, b) => a.id - b.id)[0];
    if (entry) {
      try {
        localStorage.setItem(KEY + userOf(person), JSON.stringify([...read(person), entry.id].slice(-KEEP)));
      } catch {
        // Not kept: the entry counts as unread here too.
      }
      window.dispatchEvent(new CustomEvent('v3-notices-changed'));
      return;
    }
    await new Promise((done) => setTimeout(done, APART_MS));
  }
}
