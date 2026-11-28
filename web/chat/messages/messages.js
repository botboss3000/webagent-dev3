// Renders the transcript's rows from config/web/chat/chat-messages.json. It starts empty; an
// attached session (chat/session/session.js) calls the host's showTranscript(messages) and
// addMessage(message) with messages from the API, and showStatus(text) while it opens or fails.
// Each kind of row has its own module: bubble.js, notice-rows.js (with attachments-row.js and
// text.js under them); row-kinds.js decides which a message is.
import { KINDS, kindOf, shown } from './row-kinds.js';
import { createBubbleRow } from './bubble.js';
import { noticeRow } from './notice-rows.js';
import { insertRow, rowFor } from '../transcript/ordering.js';
import { dropReplacedLive } from '../transcript/live-slot.js';
import { placeCards } from '../transcript/placement.js';
import { createAnswerFilter } from '../transcript/answers.js';
import { startGutterClock } from '../gutter/actions/time.js';
import { loadScrollConfig, mountTranscriptScroll } from '../transcript/scroll.js';
import { mountZoom } from '../transcript/zoom.js';
import { loadSessionConfig } from '../session/session-config.js';

const CONFIG = '/config/web/chat/chat-messages.json';
const STYLES = [new URL('./messages.css', import.meta.url).href, new URL('../gutter/gutter.css', import.meta.url).href, new URL('../transcript/zoom.css', import.meta.url).href];
const BUILT_IN = { common: { user: {}, agent: {} } };

function merge(base, override) {
  if (override === null || override === undefined) return base;
  if (typeof override !== 'object' || Array.isArray(override)) return override;
  const merged = { ...(base || {}) };
  for (const [key, value] of Object.entries(override)) merged[key] = merge(base?.[key], value);
  return merged;
}

/* The mount declares its profile, so the config keys follow the caller, not the window width. */
function messageProfile(config, profile) {
  return merge(config?.common || {}, config?.[profile] || {});
}

/* Every size in messages.css is a token, so a coarse pointer widens the bubbles without a second sheet. */
function loadStyles() {
  for (const href of STYLES) {
    if (document.querySelector(`link[href="${href}"]`)) continue;
    document.head.append(Object.assign(document.createElement('link'), { rel: 'stylesheet', href }));
  }
}

/* Mounts the rows into the transcript container the chat partial provides. */

export async function mountMessages(host, profile = 'desktop') {
  if (!host || host.dataset.mounted === 'yes') return host;
  loadStyles();
  let config = null;
  try {
    const response = await fetch(CONFIG, { headers: { accept: 'application/json' } });
    if (response.ok) config = await response.json();
    else console.warn(`messages: ${CONFIG} answered ${response.status}; using the coded defaults`);
  } catch (error) {
    console.warn(`messages: ${CONFIG} unreadable; using the coded defaults`, error);
  }
  config ??= BUILT_IN;
  const spec = messageProfile(config, profile);
  // Bubble paint and ink come from each side's surface block through the shared resolver.
  let paintSurface = null;
  try {
    ({ paintSurface } = await import('../../components/appearance/appearance.js'));
  } catch {
    // Without the resolver the bubbles keep their token styling.
  }
  if (typeof spec.gap_px === 'number') host.style.setProperty('--bubble-gap', `${spec.gap_px}px`);
  // edge_px per side overrides its space to the panel edge (see messages.css).
  for (const side of ['user', 'agent']) {
    const edge = spec[side]?.edge_px;
    host.style.setProperty(`--bubble-edge-${side}`, typeof edge === 'number' && edge >= 0 ? `${edge}px` : '');
  }
  // The rows go into the transcript's inner list, which carries the column gap.
  const list = host.querySelector('.chat-messages-inner') || host;
  // Room above the first message and below the last, inside the scroll: 0 unless configured.
  for (const [key, side] of [['padding_top_px', 'paddingTop'], ['padding_bottom_px', 'paddingBottom']]) {
    list.style[side] = typeof spec[key] === 'number' && spec[key] >= 0 ? `${spec[key]}px` : '';
  }
  // Messages fade out over the top and bottom edges of the scroll, fixed to the edges as they
  // scroll, so text dissolves under the header and composer instead of being cut. 0 is no fade.
  const fade = (key) => (typeof spec[key] === 'number' && spec[key] > 0 ? spec[key] : 0);
  const [top, bottom] = [fade('fade_top_px'), fade('fade_bottom_px')];
  const mask = top || bottom
    ? `linear-gradient(to bottom, transparent, #000 ${top}px, #000 calc(100% - ${bottom}px), transparent)`
    : '';
  host.style.maskImage = mask;
  host.style.webkitMaskImage = mask;
  const createRow = (message) => {
    const kind = kindOf(message);
    const how = { ...KINDS[kind], ...(spec.kinds?.[kind] || {}) };
    if (how.render === 'hidden') return null;
    if (how.render !== 'bubble') {
      const row = noticeRow(message, how, host);
      if (row) return row;
    }
    return createBubbleRow(message, { spec, how, paintSurface, host });
  };
  const answers = createAnswerFilter();
  let similarity = 0;
  const place = () => placeCards(list, () => scroll.windowing.hasEarlier());
  // Draws one message into its place; used by the window for each row it brings in.
  const draw = (message) => {
    if (!shown(message) || answers.hides(message)) return;
    const row = createRow(message);
    if (!row) return;
    const existing = rowFor(list, message.id);
    if (existing) existing.replaceWith(row);
    else insertRow(list, row);
  };
  // The anchor lands a sent message and follows the newest text; the window bounds a long
  // conversation; both are tuned by chat-scroll.json (transcript/scroll.js).
  const surface = host.closest('.chat-surface');
  const scroll = mountTranscriptScroll({
    scroller: host, inner: list, header: surface?.querySelector('.chat-panel-head') || host,
    composer: surface?.querySelector('#composer') || host, config: await loadScrollConfig(profile),
    render: draw, paint: () => { place(); host.onBatch?.(); },
  });
  const stopZoom = mountZoom({
    root: surface || host, scroller: host, inner: list, header: surface?.querySelector('.chat-panel-head') || host,
    config: (await loadSessionConfig(profile)).zoom,
  });
  host.disposeScroll = () => { scroll.destroy(); stopZoom(); host.stopGutterClock?.(); };
  host.showTranscript = (messages) => {
    scroll.anchor.reset();
    list.replaceChildren();
    const landing = scroll.windowing.open(host.closest('[data-session]')?.dataset.session || null, messages.filter(shown));
    host.dataset.transcript = 'session';
    place();
    if (landing) scroll.windowing.land(landing);
    else scroll.anchor.changed();
  };
  host.addMessage = (message) => {
    if (!shown(message) || answers.hides(message)) return;
    // Rows outside the drawn window wait; they are drawn when the reader scrolls to them.
    if (!scroll.windowing.accept(message)) return;
    const existing = rowFor(list, message.id);
    if (!existing) dropReplacedLive(list, message, similarity);
    const row = createRow(message);
    if (!row) { existing?.remove(); return; }
    if (existing) existing.replaceWith(row);
    else insertRow(list, row);
    place();
    // A new message of the user's lands near the top; anything else follows the end while the reader is there.
    if (!existing) scroll.anchor.published(message);
    else scroll.anchor.changed();
  };
  host.updateRuns = (runs) => scroll.anchor.updateRuns(runs);
  host.hasEarlier = () => scroll.windowing.hasEarlier();
  /* The server's repeat_similarity: how alike a kept closing message and the final reply may be before one is dropped. */
  host.setRepeatSimilarity = (value) => { similarity = typeof value === 'number' ? value : 0; };
  /* Runs whose user message is a panel's answer: those rows are removed and later ones skipped. */
  host.setPanelAnswers = (runs) => {
    if (!answers.set(runs)) return;
    for (const node of [...list.children]) if (node.classList.contains('bubble-row-user') && answers.has(node.dataset.runId)) node.remove();
  };
  host.placeCards = place;
  /* One quiet line in place of the rows: the session opening, or why it could not. */
  host.showStatus = (text) => {
    const line = document.createElement('p');
    line.className = 'chat-transcript-status';
    line.setAttribute('role', 'status');
    line.textContent = text;
    list.replaceChildren(line);
    host.dataset.transcript = 'status';
  };
  host.dataset.transcript = 'empty';
  host.dataset.mounted = 'yes';
  // Message ages tick once a second while the page is visible.
  host.stopGutterClock = startGutterClock(host);
  return host;
}
