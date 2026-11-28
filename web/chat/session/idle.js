// An unused chat tab stops its server traffic: after it has been hidden, or left untouched, for
// the configured time the polling stops and the live connection closes. The next input, or showing
// the tab, opens the session again. The timing is the old chat's (ui/chat/core/idle-pause.js).
import { watchIdlePause } from '../../../ui/chat/core/idle-pause.js';

/** `reopen()` draws the session fresh on resume; `progress` is the run progress (pause/resume). */
export function mountIdlePause({ config, client, progress, reopen, note }) {
  return watchIdlePause({
    getConfig: () => config,
    onPause() {
      client.disconnect();
      progress.pause();
      note('Paused while unused. Touch the chat to continue.');
    },
    onResume() {
      note('');
      progress.resume();
      void reopen().catch((error) => console.warn('chat: resume failed', error));
    },
  });
}
