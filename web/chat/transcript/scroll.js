// How the transcript scrolls, from config/web/chat/chat-scroll.json: a message you send lands
// near the top and the view then follows the newest text until you scroll yourself (anchor), a
// long conversation draws only a window of its messages and remembers your place (window), and a
// drag that starts over the header or composer scrolls the transcript too (gesture forward), and
// pulling past either end rubber-bands the rows (shared overscroll, config/web/rubber-band.json).
// The three are the old chat's modules (web/chat/core), given this chat's rows and settings.
import { mountTranscriptAnchor } from '../core/transcript-anchor.js';
import { mountTranscriptWindow } from '../core/transcript-window.js';
import { forwardFooterGestures } from '../core/footer-gesture-forward.js';
import { overscroll } from '../../components/rubber-band/rubber-band.js';
import { loadChatConfig } from '../../components/chat-config/chat-config.js';

/** The scroll settings for a mount profile, resolved by the server; without the file every block keeps its own defaults.
 *  The file owns no agent-overridable component, so no agent is named. */
export function loadScrollConfig(profile) {
  return loadChatConfig('chat-scroll.json', { profile });
}

/**
 * Mounts anchor, window and gesture forwarding on the transcript `scroller`. `render(item)` draws
 * one message row, `paint()` runs once after a batch of rows, `replaced(held, item)` names the held
 * messages a new one removed. Returns { anchor, windowing, destroy }.
 */
export function mountTranscriptScroll({ scroller, inner, header, composer, config, render, paint, replaced }) {
  const anchor = mountTranscriptAnchor({ scroller, inner, header, getProfile: () => config, userSelector: '.bubble-row-user[data-public-id]' });
  const windowing = mountTranscriptWindow({ scroller, inner, getProfile: () => config, render, paint, replaced });
  const stopGestures = config.gesture_forward?.enabled === false ? () => {}
    : forwardFooterGestures({ targets: [header, composer], scroller, markIntent: anchor.intent });
  // Pulling past the oldest or newest message stretches the rows on the shared rubber band.
  const pull = overscroll(scroller, { axis: 'y', target: inner });
  const onWheel = (event) => { pull.wheel(event.deltaY, event); };
  scroller.addEventListener('wheel', onWheel, { passive: false });
  return {
    anchor,
    windowing,
    destroy() { anchor.destroy(); windowing.destroy(); stopGestures(); pull.destroy(); scroller.removeEventListener('wheel', onWheel); },
  };
}
