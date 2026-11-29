// How the transcript scrolls, from config/web/chat/chat-scroll.json: a message you send lands
// near the top and the view then follows the newest text until you scroll yourself (anchor), a
// long conversation draws only a window of its messages and remembers your place (window), and a
// drag that starts over the header or composer scrolls the transcript too (gesture forward).
// The three are the old chat's modules (web/chat/core), given this chat's rows and settings.
import { mountTranscriptAnchor } from '../core/transcript-anchor.js';
import { mountTranscriptWindow } from '../core/transcript-window.js';
import { forwardFooterGestures } from '../core/footer-gesture-forward.js';
import { loadChatConfig } from '../../components/chat-config/chat-config.js';

/** The scroll settings for a mount profile, resolved by the server; without the file every block keeps its own defaults.
 *  The file owns no agent-overridable component, so no agent is named. */
export function loadScrollConfig(profile) {
  return loadChatConfig('chat-scroll.json', { profile });
}

/**
 * Mounts anchor, window and gesture forwarding on the transcript `scroller`. `render(item)` draws
 * one message row, `paint()` runs once after a batch of rows. Returns { anchor, windowing, destroy }.
 */
export function mountTranscriptScroll({ scroller, inner, header, composer, config, render, paint }) {
  const anchor = mountTranscriptAnchor({ scroller, inner, header, getProfile: () => config, userSelector: '.bubble-row-user[data-public-id]' });
  const windowing = mountTranscriptWindow({ scroller, inner, getProfile: () => config, render, paint });
  const stopGestures = config.gesture_forward?.enabled === false ? () => {}
    : forwardFooterGestures({ targets: [header, composer], scroller, markIntent: anchor.intent });
  return {
    anchor,
    windowing,
    destroy() { anchor.destroy(); windowing.destroy(); stopGestures(); },
  };
}
