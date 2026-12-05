// An unused chat tab stops its server traffic: after it has been hidden, or left untouched, for
// the configured time the polling stops and the live connection closes. The next input, or showing
// the tab, reconnects and fetches only what changed, without redrawing the transcript. The timing
// is the old chat's (web/chat/core/idle-pause.js).
import { watchIdlePause } from '../core/idle-pause.js';

/** `reopen()` draws the session fresh when the client holds no paused state; `progress` is the run progress (pause/resume). */
export function mountIdlePause({ config, client, progress, reopen, note }) {
  return watchIdlePause({
    getConfig: () => config,
    onPause() {
      client.pauseIdle();
      progress.pause();
      note('Paused while unused. Touch the chat to continue.');
    },
    onResume() {
      note('');
      progress.resume();
      if (client.resumeIdle()) return;
      void reopen().catch((error) => console.warn('chat: resume failed', error));
    },
  });
}
