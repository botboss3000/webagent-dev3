// Renders the transcript's rows from config/web/chat/chat-messages.json, resolved for the mount's
// profile and agent (components/chat-config). It starts empty; an
// attached session (chat/session/session.js) calls the host's showTranscript(messages) and
// addMessage(message) with messages from the API, and showStatus(text) while it opens or fails.
// Each kind of row has its own module: bubble.js, notice-rows.js (with attachments-row.js and
// text.js under them); row-kinds.js decides which a message is.
import { KINDS, kindOf, shown } from './row-kinds.js';
import { createBubbleRow } from './bubble.js';
import { noticeRow } from './notice-rows.js';
import { insertRow, rowFor } from '../transcript/ordering.js';
import { replacedBy } from '../transcript/live-slot.js';
import { placeCards } from '../transcript/placement.js';
import { createAnswerFilter } from '../transcript/answers.js';
import { startGutterClock } from '../gutter/actions/time.js';
import { loadScrollConfig, mountTranscriptScroll } from '../transcript/scroll.js';
import { mountZoom } from '../transcript/zoom.js';
import { loadSessionConfig } from '../session/session-config.js';
import { agentStylesOf, loadChatConfig } from '../../components/chat-config/chat-config.js';

const STYLES = [new URL('./messages.css', import.meta.url).href, new URL('../../shared-assets/shared/css/markdown.css', import.meta.url).href, new URL('../gutter/gutter.css', import.meta.url).href, new URL('../transcript/zoom.css', import.meta.url).href];
// The rows when chat-messages.json cannot be read, so the transcript never disappears.
const BUILT_IN = { user: {}, agent: {} };

/* Every size in messages.css is a token, so a coarse pointer widens the bubbles without a second sheet. */
function loadStyles() {
  for (const href of STYLES) {
    if (document.querySelector(`link[href="${href}"]`)) continue;
    document.head.append(Object.assign(document.createElement('link'), { rel: 'stylesheet', href }));
  }
}

/* Mounts the rows into the transcript container the chat partial provides. */

export async function mountMessages(host, profile = 'desktop', agent = '') {
  if (!host || host.dataset.mounted === 'yes') return host;
  loadStyles();
  const spec = await loadChatConfig('chat-messages.json', { agent, profile, fallback: BUILT_IN });
  // Bubble paint and ink come from each side's surface block through the shared resolver.
  let paintSurface = null;
  try {
    const appearance = await import('../../components/appearance/appearance.js');
    // The agent's own style recipes lie over the shared ones.
    paintSurface = (element, surface) => appearance.paintSurface(element, surface, agentStylesOf(spec));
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
  // Room above the first message, inside the scroll: 0 unless configured. The room below the last
  // follows the composer's height (the anchor's setBottomGap, after the scroll mounts).
  const sizePx = (key) => (typeof spec[key] === 'number' && spec[key] >= 0 ? spec[key] : null);
  list.style.paddingTop = sizePx('padding_top_px') === null ? '' : `${sizePx('padding_top_px')}px`;
  // The welcome sits above the list, outside its padding: it reads the same room (#603).
  host.style.setProperty('--chat-messages-pad-top', list.style.paddingTop);
  // Messages fade out over the top and bottom edges of the scroll, fixed to the edges as they
  // scroll, so text dissolves under the header and composer instead of being cut. 0 is no fade.
  const fade = (key) => (typeof spec[key] === 'number' && spec[key] > 0 ? spec[key] : 0);
  const [top, bottom] = [fade('fade_top_px'), fade('fade_bottom_px')];
  const mask = top || bottom
    ? `linear-gradient(to bottom, transparent, #000 ${top}px, #000 calc(100% - ${bottom}px), transparent)`
    : '';
  host.style.maskImage = mask;
  host.style.webkitMaskImage = mask;
  // Who is in a chat with others (sharing/people-state.js readersView), null while it is one person's.
  let people = null;
  // Runs whose waiting message was taken back while this chat was open; a read message says so itself.
  const withdrawn = new Set();
  const takenBack = (message) => message.role === 'user' && [message.run_id, message.turn_id, message.id].some((id) => withdrawn.has(id));
  const createRow = (message) => {
    const kind = kindOf(message);
    const how = { ...KINDS[kind], ...(spec.kinds?.[kind] || {}) };
    if (how.render === 'hidden') return null;
    // A run notice whose run is no longer the session's newest has had its turn: the run's
    // activity group carries the stop from here on, and the transcript shows no card for it.
    if (kind === 'run_notice' && message.run_id && latestRunId && message.run_id !== latestRunId) return null;
    if (how.render !== 'bubble') {
      const row = noticeRow(message, how, host);
      if (row) return row;
    }
    return createBubbleRow(takenBack(message) ? { ...message, withdrawn: true } : message, { spec, how, paintSurface, host, people });
  };
  const answers = createAnswerFilter();
  let similarity = 0;
  // The session's newest run id, from the snapshots `updateRuns` delivers: a notice older
  // than it is folded into its run's activity group instead of the transcript.
  let latestRunId = '';
  const latestOf = (runs) => {
    let latest = null;
    for (const run of runs || []) {
      if (!latest || Number(run.created_at || 0) >= Number(latest.created_at || 0)) latest = run;
    }
    return latest?.id || '';
  };
  const place = () => placeCards(list, () => scroll.windowing.hasEarlier());
  // Each drawn row's message as JSON, so a redraw keeps a row whose message did not change.
  const drawnAs = new WeakMap();
  // During a same-session redraw, the existing rows the window kept as they were.
  let kept = null;
  // Draws one message into its place, keeping its row when the message is unchanged; used by the window for each row it brings in.
  const draw = (message) => {
    if (!shown(message) || answers.hides(message)) return;
    const existing = rowFor(list, message.id);
    const drawn = JSON.stringify(message);
    if (existing && drawnAs.get(existing) === drawn) { kept?.add(existing); return; }
    const row = createRow(message);
    if (!row) return;
    drawnAs.set(row, drawn);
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
    replaced: (held, message) => replacedBy(held, message, similarity),
  });
  scroll.anchor.setBottomGap(sizePx('padding_bottom_px') ?? 0);
  const stopZoom = mountZoom({
    root: surface || host, scroller: host, inner: list, header: surface?.querySelector('.chat-panel-head') || host,
    config: (await loadSessionConfig(profile)).zoom,
  });
  // Reads each new agent reply to screen readers once. The transcript log itself is aria-live off,
  // because a streamed reply replaces its row on every update and would be re-read each time; here a
  // reply is spoken when its updates pause (it completed, or stopped for a while), and never again.
  const spoken = new Set();
  const pendingReplies = new Map();
  const replyRegion = document.createElement('div');
  replyRegion.className = 'chat-reply-announcer';
  replyRegion.setAttribute('role', 'status');
  replyRegion.setAttribute('aria-live', 'polite');
  replyRegion.style.cssText = 'position:absolute;width:1px;height:1px;margin:-1px;overflow:hidden;clip:rect(0 0 0 0);white-space:nowrap';
  host.append(replyRegion);
  const announceReply = (message) => {
    if (message.role !== 'assistant' || spoken.has(message.id)) return;
    const text = typeof message.content === 'string' ? message.content.trim() : '';
    if (!text) return;
    clearTimeout(pendingReplies.get(message.id));
    pendingReplies.set(message.id, setTimeout(() => {
      pendingReplies.delete(message.id);
      spoken.add(message.id);
      replyRegion.textContent = text.length > 600 ? text.slice(0, 600) + '…' : text;
    }, 1500));
  };
  host.disposeScroll = () => {
    for (const timer of pendingReplies.values()) clearTimeout(timer);
    pendingReplies.clear();
    scroll.destroy(); stopZoom(); host.stopGutterClock?.();
  };
  // Opt-in focus and scroll trace for diagnosing UI bugs (ui_design skill): with localStorage
  // 'webagent.debug.focus' set to '1' the console shows what scrolled the transcript, what took
  // focus and which row holding a field was removed. It names elements only, never their text.
  if (globalThis.localStorage?.getItem('webagent.debug.focus') === '1') {
    const name = (node) => node ? node.tagName?.toLowerCase() + (node.id ? '#' + node.id : '') + [...(node.classList || [])].map(c => '.' + c).join('') : 'none';
    const caller = () => new Error().stack.split('\n').slice(2, 6).map(line => line.trim()).join(' < ');
    let last = host.scrollTop;
    host.addEventListener('scroll', () => { console.log('[focus-debug] scroll', last, '→', host.scrollTop); last = host.scrollTop; }, { passive: true });
    // Scroll events arrive after the move, so the code that moved the view is logged where it writes the position.
    const top = Object.getOwnPropertyDescriptor(Element.prototype, 'scrollTop');
    Object.defineProperty(host, 'scrollTop', { configurable: true, get() { return top.get.call(this); },
      set(value) { console.log('[focus-debug] set scrollTop', top.get.call(this), '→', value, caller()); top.set.call(this, value); } });
    const scrollTo = host.scrollTo.bind(host);
    host.scrollTo = (...args) => { console.log('[focus-debug] scrollTo', JSON.stringify(args[0]), caller()); scrollTo(...args); };
    const intoView = Element.prototype.scrollIntoView;
    Element.prototype.scrollIntoView = function (...args) { if (list.contains(this)) console.log('[focus-debug] scrollIntoView', name(this), this.dataset?.publicId || '', caller()); return intoView.apply(this, args); };
    document.addEventListener('focusout', (event) => console.log('[focus-debug] blur', name(event.target), 'to', name(event.relatedTarget), 'connected', event.target.isConnected, caller()), true);
    new MutationObserver((records) => {
      for (const record of records) for (const node of record.removedNodes) {
        if (node.matches?.('input,textarea,[contenteditable]') || node.querySelector?.('input,textarea,[contenteditable]')) console.log('[focus-debug] removed', name(node), 'still connected', node.isConnected, 'from', name(record.target));
      }
    }).observe(list, { childList: true, subtree: true });
  }
  host.showTranscript = (messages) => {
    const session = host.closest('[data-session]')?.dataset.session || null;
    // Redrawing the same session (a reopen after undo or a rewritten history) patches it: rows
    // whose message is unchanged, panel cards and activity groups stay with their scroll place
    // and focus; changed rows are redrawn and rows no longer in the window removed.
    const same = Boolean(session) && host.dataset.transcriptSession === session;
    const focused = same ? document.activeElement : null;
    // Write the old session's pending saved place while its rows are still drawn.
    if (!same) { scroll.windowing.flush(); scroll.anchor.reset(); list.replaceChildren(); }
    else list.querySelectorAll(':scope > .chat-transcript-status').forEach((node) => node.remove());
    const before = [...list.children].filter((node) => node.dataset.publicId);
    host.dataset.transcriptSession = session || '';
    kept = new Set();
    const landing = scroll.windowing.open(session, messages.filter(shown));
    const stale = before.filter((node) => node.isConnected && !kept.has(node));
    kept = null;
    stale.forEach((node) => node.remove());
    if (stale.length) host.onBatch?.();
    host.dataset.transcript = 'session';
    place();
    // Moving a panel card into place blurs the field typed in; give it its focus back.
    if (focused && focused !== document.activeElement && list.contains(focused)) focused.focus({ preventScroll: true });
    if (landing && !same) scroll.windowing.land(landing);
    else scroll.anchor.changed();
  };
  host.addMessage = (message) => {
    if (!shown(message)) return;
    // Live replies are announced whether or not their row is in the drawn window.
    announceReply(message);
    // Every message enters the window's memory, a panel answer that draws no row too (it closes the
    // run's live slot). Rows outside the drawn window wait until the reader scrolls to them.
    if (!scroll.windowing.accept(message) || answers.hides(message)) return;
    const existing = rowFor(list, message.id);
    // A message already drawn exactly as delivered keeps its row, its fields and their focus.
    if (existing && drawnAs.get(existing) === JSON.stringify(message)) return;
    const row = createRow(message);
    if (!row) { existing?.remove(); return; }
    drawnAs.set(row, JSON.stringify(message));
    if (existing) existing.replaceWith(row);
    else insertRow(list, row);
    place();
    // A new message of the user's lands near the top; anything else follows the end while the reader is there.
    if (!existing) scroll.anchor.published(message);
    else scroll.anchor.changed();
  };
  /* Messages the server deleted without a replacement (removed_notices): out of the window's memory and the list. */
  host.removeMessages = (ids) => {
    if (!ids?.length) return;
    scroll.windowing.remove(ids);
    // A notice row an older run's group took is no longer in the window: remove it by id too.
    for (const id of ids) rowFor(list, id)?.remove();
    scroll.anchor.changed();
  };
  // The name a row's writer label shows.
  const writerOf = (row) => row.querySelector('.bubble-writer, .notice-label')?.textContent || '';
  /* Who takes part changed or became known: messages of people that now read differently are drawn again. */
  host.setPeople = (next) => {
    if (JSON.stringify(next) === JSON.stringify(people)) return;
    people = next;
    for (const row of [...list.querySelectorAll(':scope > .bubble-row')]) {
      const drawn = drawnAs.get(row);
      const message = drawn && JSON.parse(drawn);
      if (!message || kindOf(message) !== 'user') continue;
      const fresh = createRow(message);
      if (!fresh || (fresh.className === row.className && writerOf(fresh) === writerOf(row))) continue;
      drawnAs.set(fresh, drawn);
      row.replaceWith(fresh);
    }
    scroll.anchor.changed();
  };
  /* The stream's list of taken-back runs: their messages on screen are marked, others when they are drawn. */
  host.setWithdrawn = (runs) => {
    const fresh = (runs || []).filter((id) => !withdrawn.has(id));
    if (!fresh.length) return;
    for (const id of fresh) withdrawn.add(id);
    for (const row of [...list.querySelectorAll(':scope > .bubble-row-user:not(.bubble-row-withdrawn)')]) {
      const drawn = drawnAs.get(row);
      const message = drawn && JSON.parse(drawn);
      if (!message || !takenBack(message)) continue;
      const marked = createRow(message);
      drawnAs.set(marked, drawn);
      row.replaceWith(marked);
    }
    scroll.anchor.changed();
  };
  host.updateRuns = (runs) => {
    latestRunId = latestOf(runs);
    // A notice whose run is no longer the newest leaves the transcript for its run's group.
    if (latestRunId) {
      for (const node of list.querySelectorAll(':scope > .notice-row')) {
        if (node.dataset.noticeRunId && node.dataset.noticeRunId !== latestRunId) node.remove();
      }
    }
    scroll.anchor.updateRuns(runs);
  };
  /* The composer is sending: the next user row to arrive is that message and flies in; others land at once. */
  host.armSend = () => { scroll.windowing.forget(); scroll.anchor.armSend(); };
  host.hasEarlier = () => scroll.windowing.hasEarlier();
  /* Older messages of a chat opened by its tail: has() whether the server holds more, load() the next page. */
  host.setOlder = ({ has, load }) => scroll.windowing.setOlder({ has, load: async () => ((await load()) || []).filter(shown) });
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
  /* A line in a chat with no messages yet (the guest line, why a chat could not start): the welcome stays above it. */
  host.showNotice = (text) => { host.showStatus(text); host.dataset.transcript = 'notice'; };
  host.dataset.transcript = 'empty';
  host.dataset.mounted = 'yes';
  // Message ages tick once a second while the page is visible.
  host.stopGutterClock = startGutterClock(host);
  return host;
}
