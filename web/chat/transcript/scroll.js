// How the transcript scrolls, from config/web/chat/chat-scroll.json: a message you send lands
// near the top and the view then follows the newest text until you scroll yourself (anchor), a
// long conversation draws only a window of its messages and remembers your place (window), and a
// drag that starts over the header or composer scrolls the transcript too (gesture forward).
// The three are the old chat's modules (ui/chat/core), given this chat's rows and settings.
import { mountTranscriptAnchor } from '../../../ui/chat/core/transcript-anchor.js';
import { mountTranscriptWindow } from '../../../ui/chat/core/transcript-window.js';
import { forwardFooterGestures } from '../../../ui/chat/core/footer-gesture-forward.js';

const CONFIG = '/config/web/chat/chat-scroll.json';
let loaded;

function merge(base, override) {
  if (override === null || override === undefined) return base;
  if (typeof override !== 'object' || Array.isArray(override)) return override;
  const merged = { ...(base || {}) };
  for (const [key, value] of Object.entries(override)) merged[key] = merge(base?.[key], value);
  return merged;
}

/** The scroll settings for a mount profile; without the file every block keeps its own defaults. */
export async function loadScrollConfig(profile) {
  loaded ??= fetch(CONFIG, { headers: { accept: 'application/json' } }).then((response) => (response.ok ? response.json() : {})).catch(() => ({}));
  const config = await loaded;
  return merge(config.common || {}, config[profile] || {});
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
