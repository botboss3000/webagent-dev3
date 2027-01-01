// The names of chats, for the tabs and questions of the Browser page.
import { door } from './door.js';

/** chat id → name, as last read. */
const known = new Map();
/** A chat without a name yet, or an archived one, is not asked for at every change of the tabs. */
const AGAIN_MS = 10_000;
/** New chats get their name a little later, and names change. */
const OLD_MS = 60_000;
let readAt = -Infinity;
let reading = null;

export const chatNames = {
  known,
  /** The names, read again when they are old or one of `ids` ('' aside) has none. */
  async read(ids) {
    const age = performance.now() - readAt;
    if (age > OLD_MS || (age > AGAIN_MS && ids.some((id) => id && !known.get(id)))) {
      readAt = performance.now();
      reading = door().request('/sessions?status=active&limit=100').catch(() => ({}));
    }
    for (const chat of (await reading)?.sessions || []) if (chat.title) known.set(chat.id, chat.title);
    return known;
  },
  /** Another person uses this chat now (a website's chat): the names are not theirs. */
  forget() { known.clear(); readAt = -Infinity; reading = null; },
};
