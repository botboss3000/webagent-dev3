// How the transcript scrolls, from config/web/chat/chat-scroll.json: a message you send lands
// near the top and the view then follows the newest text until you scroll yourself (anchor), a
// long conversation draws only a window of its messages and remembers your place (window), and a
// drag that starts over the header or composer scrolls the transcript too (gesture forward), and
// pulling past either end rubber-bands the rows (shared overscroll, config/web/rubber-band.json).
// A sent message glides up from the composer while the view scrolls to its landing spot
// (user_turn_anchor.send_animation); the anchor module runs both halves of that flight.
// The three are the old chat's modules (web/chat/core), given this chat's rows and settings.
import { mountTranscriptAnchor } from '../core/transcript-anchor.js';
import { mountTranscriptWindow } from '../core/transcript-window.js';
import { forwardFooterGestures } from '../core/footer-gesture-forward.js';
import { overscroll, innerScrolls } from '../../components/rubber-band/rubber-band.js';
import { loadChatConfig } from '../../components/chat-config/chat-config.js';

// Wheel steps below this (px) come from a trackpad, not a mouse notch.
const TRACKPAD_STEP_PX = 40;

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
  const anchor = mountTranscriptAnchor({ scroller, inner, header, composer, layer: scroller.closest('.chat-surface'), getProfile: () => config, userSelector: '.bubble-row-user:not(.bubble-row-other)[data-public-id]' });
  const windowing = mountTranscriptWindow({ scroller, inner, getProfile: () => config, render, paint, replaced });
  const stopGestures = config.gesture_forward?.enabled === false ? () => {}
    : forwardFooterGestures({ targets: [header, composer], scroller, markIntent: anchor.intent });
  // Pulling past the oldest or newest message stretches the rows on the shared rubber band.
  const pull = overscroll(scroller, { axis: 'y', target: inner });
  // Trackpad-sized steps scroll at once, as the carousel does: the browser's animated scroll lags
  // behind them, so the band would misread where the edge is. Mouse notches keep the animation.
  const onWheel = (event) => {
    // A nested scroller (an activity transcript) takes the wheel until it reaches its own edge.
    if (innerScrolls(event.target, scroller, event.deltaY)) return;
    if (pull.wheel(event.deltaY, event)) return;
    const step = Math.abs(event.deltaY);
    if (event.deltaMode !== 0 || !step || step >= TRACKPAD_STEP_PX || Math.abs(event.deltaX) > step) return;
    scroller.scrollBy({ top: event.deltaY, behavior: 'instant' });
    event.preventDefault();
  };
  scroller.addEventListener('wheel', onWheel, { passive: false });
  return {
    anchor,
    windowing,
    destroy() { anchor.destroy(); windowing.destroy(); stopGestures(); pull.destroy(); scroller.removeEventListener('wheel', onWheel); },
  };
}
