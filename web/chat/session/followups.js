// Queued messages: a message sent while the agent works waits in a queue and joins at its next
// step. Each waiting user row shows its delivery state with Send now, Cancel and (for a held
// queue) Resume. The queue logic is the old chat's (web/chat/core/followup-queue.js); this file
// gives it the transcript list and the keys, and loads the styles.
import { mountFollowupQueue } from '../core/followup-queue.js';

const STYLES = new URL('./followups.css', import.meta.url).href;

export function mountFollowups({ list, client, getSession, canWrite, guard, note, keys, onSnapshot, resend }) {
  if (!document.querySelector(`link[href="${STYLES}"]`)) {
    document.head.append(Object.assign(document.createElement('link'), { rel: 'stylesheet', href: STYLES }));
  }
  return mountFollowupQueue({ root: list, client, getSession, canWrite, guard, note, keyId: keys.keyId, forgetKey: keys.forgetKey, onSnapshot, resend });
}
