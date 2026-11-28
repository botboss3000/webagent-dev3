// Renders the transcript's bubbles from config/web/chat/chat-messages.json. Sample messages fill
// it until a session is attached (chat/session/session.js), which then calls the host's
// showTranscript(messages) and addMessage(message) with messages from the API.

import { openChatImagePreview } from '../../../ui/chat/core/image-preview.js';

import { icon } from '../../components/icon/icon.js';

const CONFIG = '/config/web/chat/chat-messages.json';

// How each kind of stored message is drawn, as the legacy chat drew them (ui/chat/core/message-view.js).
// chat-messages.json "kinds" overrides each `render`: bubble | activity | card | line | hidden.
//   background_update  an agent_message carrying platform_notice.notices (sub-agents, broker builds,
//                      background tool calls): one compact expandable row per notice
//   run_notice         role "notice": a run stopped, failed or paused, as a small card
//   system             role "system": a one-line status
//   agent_message      another agent's message: a bubble labelled with its sender
//   operator           an agent operator's message: a bubble labelled "(Agent Operator)"
//   user / assistant   ordinary bubbles
const KINDS = {
  background_update: { render: 'activity', max_rows: 20 },
  run_notice: { render: 'card' },
  system: { render: 'line' },
  agent_message: { render: 'bubble', label: true },
  operator: { render: 'bubble', label: true },
  user: { render: 'bubble' },
  assistant: { render: 'bubble' },
};

/* The kind key a stored message belongs to. */
function kindOf(message) {
  if (message.role === 'notice') return 'run_notice';
  if (message.role === 'system') return 'system';
  if (message.message_kind === 'agent_message' && Array.isArray(message.platform_notice?.notices) && message.platform_notice.notices.length) return 'background_update';
  if (message.message_kind === 'agent_message') return 'agent_message';
  if (message.message_kind === 'operator') return 'operator';
  return message.role === 'user' ? 'user' : 'assistant';
}

const SAMPLES = [
  { role: 'user', text: 'Can you summarise what we changed in the composer today?' },
  {
    role: 'agent',
    text: 'Three releases landed: the field takes its own row when the composer is active, the bar is sized from its whole grid, and a configured size below 44 px still keeps a full touch target.',
  },
  { role: 'agent', text: 'This bubble is a placeholder, so the surfaces and wrapping can be checked at both widths.' },
  { role: 'user', text: 'Good. Keep going with the messages config.' },
  { role: 'agent', text: 'Will do. Next up is the header, then the scroll behaviour under the composer.' },
  { role: 'user', text: 'How does a long message wrap?' },
  {
    role: 'agent',
    text: 'Like this: a long reply wraps inside the bubble at the column width, keeps the same corner as a one-line bubble, and never pushes the composer down. This one runs on for several lines on purpose so the wrapping and line spacing can be judged on a phone and on a wide desktop column alike.',
  },
  { role: 'user', text: 'ok' },
  { role: 'agent', text: 'Short replies stay pills.' },
  { role: 'user', text: 'What about lists?\n- one\n- two\n- three' },
  { role: 'agent', text: 'Line breaks are kept:\n1. First item\n2. Second item\n3. Third item' },
  { role: 'user', text: 'Scroll test message one.' },
  { role: 'agent', text: 'Scroll test reply one, a little longer than the message it answers.' },
  { role: 'user', text: 'Scroll test message two, with a URL https://dev.webagent.live/web/index.html#/chat that should wrap.' },
  { role: 'agent', text: 'Scroll test reply two.' },
  { role: 'user', text: 'Scroll test message three.' },
  {
    role: 'agent',
    text: 'Scroll test reply three. These last few exist so the transcript is taller than the panel and passes behind the composer and the header when it scrolls.',
  },
  { role: 'user', text: 'Last one before the composer.' },
  { role: 'agent', text: 'This is the newest message, at the bottom of the transcript.' },
];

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

/* Every size here is a token, so a coarse pointer widens the bubbles without a second sheet. */
const STYLES = `
.chat-messages-inner { display: flex; flex-direction: column; gap: var(--bubble-gap, 10px); }
.bubble-row { display: flex; }
/* Each side's space to its panel edge. User bubbles default to the bubble padding, so a bubble's
   edge sits as far in from the right as an unfilled agent reply's text sits from the left. */
.bubble-row-user { justify-content: flex-end; padding-inline-end: var(--bubble-edge-user, var(--bubble-pad)); }
.bubble-row-agent { justify-content: flex-start; padding-inline-start: var(--bubble-edge-agent, 0px); }
/* The corner is half the height of a one-line bubble (one line of text plus its padding), so a
   single line is a pill and a longer bubble keeps the same corner. radius_px in config overrides it. */
.bubble { padding: var(--bubble-pad); border-radius: var(--bubble-radius, calc(0.5lh + var(--bubble-pad)));
  font-size: var(--font-body); line-height: 1.4; overflow-wrap: anywhere; white-space: pre-wrap; }
/* User and agent paints come from chat-messages.json through the shared resolver. */
/* Agent replies are Markdown: block elements space themselves, so pre-wrap is dropped there. */
.bubble.bubble-md { white-space: normal; }
.bubble-md > :first-child { margin-top: 0; }
.bubble-md > :last-child { margin-bottom: 0; }
.bubble-md p, .bubble-md ul, .bubble-md ol, .bubble-md pre, .bubble-md blockquote, .bubble-md table { margin: 0 0 0.6em; }
.bubble-md ul, .bubble-md ol { padding-inline-start: 1.4em; }
.bubble-md h1, .bubble-md h2, .bubble-md h3, .bubble-md h4 { margin: 0.8em 0 0.4em; font-size: 1em; font-weight: 650; }
.bubble-md code { font-family: var(--font-mono, ui-monospace, monospace); font-size: 0.92em;
  background: var(--bg-tint); border-radius: 4px; padding: 0.1em 0.3em; }
.bubble-md pre { overflow-x: auto; background: var(--bg-tint); border-radius: var(--r-2, 8px); padding: 10px 12px; }
.bubble-md pre code { background: none; padding: 0; }
.bubble-md a { color: var(--accent, var(--brand)); }
.bubble-md table { border-collapse: collapse; display: block; overflow-x: auto; }

.bubble-md th, .bubble-md td { border: 1px solid var(--border); padding: 4px 8px; }
/* Background updates, run notices and system lines: quiet rows, not bubbles. */
.notice-row { display: flex; flex-direction: column; gap: 2px; padding-inline: var(--bubble-pad); color: var(--fg-2); font-size: 13px; }
.notice-card { margin: 0 var(--bubble-pad); padding: 10px 12px; border-radius: 14px; background: var(--bg-tint); color: var(--fg-1); font-size: 13px; }
.notice-card strong { display: block; margin-bottom: 2px; }
.notice-label { display: block; margin: 0 var(--bubble-pad) 2px; color: var(--fg-2); font-size: 12px; }
`;

function injectStyles() {
  if (document.getElementById('chat-messages-styles')) return;
  const style = document.createElement('style');
  style.id = 'chat-messages-styles';
  style.textContent = STYLES;
  document.head.append(style);
}

// The bubbles when chat-messages.json is absent or names no surface: no fill, no border, and
// the theme's text colour (black in light, white in dark).
const BUBBLE_DEFAULT = { style: 'plain', fill: null, ink: 'theme' };
const BUILT_IN = { common: { user: {}, agent: {} } };

/* Mounts the bubbles into the transcript container the chat partial provides. */

export async function mountMessages(host, profile = 'desktop') {
  if (!host || host.dataset.mounted === 'yes') return host;
  injectStyles();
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
  // edge_px per side overrides its space to the panel edge (see the row rules above).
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
  // One bubble per message; the API's assistant role is the agent side.
  const createRow = (message) => {
    const kind = kindOf(message);
    const how = { ...KINDS[kind], ...(spec.kinds?.[kind] || {}) };
    if (how.render === 'hidden') return null;
    if (how.render !== 'bubble') {
      const row = noticeRow(message, how);
      if (row) return row;
    }
    const role = message.role === 'user' ? 'user' : 'agent';
    const side = (role === 'user' ? spec.user : spec.agent) || {};
    const row = document.createElement('div');
    row.className = `bubble-row bubble-row-${role}`;
    // publicId is the key the ported activity groups anchor to (ui/chat/elements).
    if (message.id) row.dataset.messageId = row.dataset.publicId = message.id;
    // Presented panels (chat/panels) follow the last row of the run that made them.
    if (message.run_id || message.turn_id) row.dataset.runId = message.run_id || message.turn_id;
    const bubble = document.createElement('div');
    bubble.className = `bubble bubble-${role}`;
    if (typeof side.max_width_pct === 'number') bubble.style.maxWidth = `${side.max_width_pct}%`;
    if (typeof side.radius_px === 'number') bubble.style.setProperty('--bubble-radius', `${side.radius_px}px`);
    if (paintSurface) paintSurface(bubble, side.surface || BUBBLE_DEFAULT);
    fillBubble(bubble, role, message.content ?? message.text ?? '');
    const surface = host.closest('[data-session]');
    appendAttachments(bubble, message.attachments, surface?.dataset.session, surface?.resolveAsset);
    if (how.label !== false && (kind === 'agent_message' || kind === 'operator')) {
      const name = kind === 'operator'
        ? `${message.author?.display_name || message.author?.user_id || message.author_id || 'Human'} (Agent Operator)`
        : message.author_name || 'Message from another agent';
      bubble.prepend(Object.assign(document.createElement('span'), { className: 'notice-label', textContent: name }));
    }
    row.append(bubble);
    return row;
  };
  // Follows new messages only while the reader is at the bottom already.
  const atBottom = () => host.scrollHeight - host.scrollTop - host.clientHeight < 48;
  const toBottom = () => { host.scrollTop = host.scrollHeight; };

  host.showTranscript = (messages) => {
    list.replaceChildren(...messages.filter(shown).map(createRow).filter(Boolean));
    host.dataset.transcript = 'session';
    toBottom();
  };
  host.addMessage = (message) => {
    if (!shown(message)) return;
    const follow = atBottom();
    const existing = message.id && list.querySelector(`[data-message-id="${CSS.escape(message.id)}"]`);
    const row = createRow(message);
    if (!row) { existing?.remove(); return; }
    if (existing) existing.replaceWith(row);
    else list.append(row);
    if (follow) toBottom();
  };
  list.replaceChildren(...SAMPLES.map(createRow));
  host.dataset.transcript = 'samples';
  host.dataset.mounted = 'yes';
  return host;
}

/* Public user and agent messages are shown; other roles wait for their own components. */
/* A message's files, as the old message view drew them: images as tiles that open full size,
   other files as named download links. Content is read with the session cookie. */
/* `resolveAsset` (a host without the cookie) turns a file's URL into one this page may show. */
function appendAttachments(bubble, files, sessionId, resolveAsset = null) {
  if (!Array.isArray(files) || !files.length || !sessionId) return;
  const row = document.createElement('div');
  row.className = 'chat-attachments';
  for (const file of files) {
    if (typeof file?.id !== 'string' || !/^[0-9a-f-]{36}$/i.test(file.id)) continue;
    const link = document.createElement('a');
    link.href = `/api/v3/sessions/${encodeURIComponent(sessionId)}/attachments/${encodeURIComponent(file.id)}/content`;
    link.target = '_blank';
    link.rel = 'noopener';
    const name = file.name || 'Attachment';
    const image = file.preview === true || /^image\//i.test(file.media_type || '') || /\.(?:png|jpe?g|gif|webp|avif|bmp|svg)$/i.test(name);
    if (image) {
      link.className = 'chat-attachment-image';
      link.title = name;
      const img = Object.assign(document.createElement('img'), { alt: name, loading: 'lazy', decoding: 'async' });
      if (!resolveAsset) img.src = link.href;
      link.append(img);
    } else {
      link.className = 'chat-attachment-file';
      link.textContent = name;
      link.download = name;
    }
    // An image tile opens the viewer, paged across this message's images; modified clicks keep the browser's behaviour.
    if (image) link.addEventListener('click', (event) => {
      if (event.button !== 0 || event.metaKey || event.ctrlKey || event.shiftKey || event.altKey) return;
      event.preventDefault();
      const img = link.querySelector('img');
      const src = img?.currentSrc || img?.getAttribute('src') || link.getAttribute('href');
      if (src) openChatImagePreview(src, name, link);
    });
    if (resolveAsset) {
      const url = link.href;
      link.removeAttribute('href');
      void resolveAsset(url).then((local) => {
        link.href = local;
        const img = link.querySelector('img');
        if (img) img.src = local;
      }).catch(() => { link.title = 'Reconnect to view this file'; });
    }
    row.append(link);
  }
  if (row.childElementCount) bubble.append(row);
}

function shown(message) {
  return message && ['user', 'assistant', 'agent', 'notice', 'system'].includes(message.role);
}

/* Fills `target` with Markdown when the page has marked and DOMPurify, else plain text. */
function fillText(target, text) {
  if (window.marked?.parse && window.DOMPurify?.sanitize) {
    target.innerHTML = window.DOMPurify.sanitize(window.marked.parse(String(text), { gfm: true, breaks: true }));
    for (const link of target.querySelectorAll('a[href]')) { link.target = '_blank'; link.rel = 'noopener noreferrer'; }
  } else target.textContent = String(text);
}

const NOTICE_STATE = { completed: 'finished', waiting_approval: 'waiting for approval', slow: 'running slow', stalled: 'stalled', failed: 'failed', cancelled: 'failed' };
const SAFE_ID = /^[-A-Za-z0-9_]{1,128}$/;

/* A quiet row for a message that is not a conversation turn: a background update (one expandable
   line per sub-agent, build or background call), a run notice card, or a system line. */
function noticeRow(message, how) {
  const row = document.createElement('div');
  row.className = 'bubble-row notice-row';
  if (message.id) row.dataset.messageId = row.dataset.publicId = message.id;
  if (message.run_id || message.turn_id) row.dataset.runId = message.run_id || message.turn_id;
  const kind = kindOf(message);
  if (kind === 'background_update') {
    // The same row the legacy chat built: data-subagent-notices and data-notice-kinds are what
    // the activity group (ui/chat/elements) looks for to fold these under its "N tool calls" summary
    // and to count them as builds, background calls and sub-agents.
    const notices = message.platform_notice.notices.slice(0, how.max_rows || 20);
    const article = document.createElement('article');
    article.className = 'v3-message v3-subagent-notices';
    Object.assign(article.dataset, { publicId: message.id || '', msgId: message.id || '', seq: String(message.seq ?? ''), created: String(message.created_at ?? ''),
      turnId: message.run_id || message.turn_id || '', subagentNotices: String(notices.length) });
    article.dataset.noticeKinds = JSON.stringify(notices.reduce((kinds, notice) => {
      const name = notice.source === 'build' ? 'build' : notice.source === 'tool' ? 'background call' : 'sub-agent';
      kinds[name] = (kinds[name] || 0) + 1;
      return kinds;
    }, {}));
    for (const notice of notices) {
      const source = notice.source || (notice.spawn ? 'sub_agent' : 'session');
      const entry = document.createElement('details');
      entry.className = 'v3-subagent-row';
      const summary = document.createElement('summary');
      const glyph = document.createElement('span');
      glyph.innerHTML = icon(source === 'build' ? 'hammer' : source === 'tool' ? 'zap' : 'bot', 13);
      const fallback = source === 'build' ? 'Build' : source === 'tool' ? 'Background call' : 'Sub-agent';
      const state = NOTICE_STATE[notice.status] || String(notice.status || 'ended');
      summary.append(glyph, ` ${notice.title || fallback} · ${state}`);
      entry.append(summary);
      if (typeof notice.reason === 'string' && notice.reason) entry.append(Object.assign(document.createElement('p'), { className: 'v3-subagent-reason', textContent: `Reason: ${notice.reason}` }));
      const report = document.createElement('div');
      report.className = 'v3-subagent-report';
      fillText(report, typeof notice.reply === 'string' && notice.reply ? notice.reply : '(no reply text)');
      entry.append(report);
      if (typeof notice.session_id === 'string' && SAFE_ID.test(notice.session_id)) {
        if (Array.isArray(notice.attachments)) {
          const files = document.createElement('div');
          files.className = 'v3-subagent-files';
          for (const file of notice.attachments.slice(0, 4)) {
            if (typeof file?.id !== 'string' || !SAFE_ID.test(file.id)) continue;
            files.append(Object.assign(document.createElement('img'), { loading: 'lazy', decoding: 'async', alt: file.name || 'capture',
              src: `/api/v3/sessions/${encodeURIComponent(notice.session_id)}/attachments/${encodeURIComponent(file.id)}/content` }));
          }
          if (files.childElementCount) entry.append(files);
        }
        entry.append(Object.assign(document.createElement('a'), { className: 'v3-subagent-link', href: `/app?session_id=${encodeURIComponent(notice.session_id)}`,
          textContent: source === 'session' ? 'Open session' : 'Open sub-agent session' }));
      }
      article.append(entry);
    }
    return article.childElementCount ? article : null;
  }
  if (kind === 'run_notice') {
    const notice = message.content && typeof message.content === 'object' ? message.content : {};
    const card = document.createElement('div');
    card.className = 'notice-card';
    const title = ({ failed: 'Run failed', paused: 'Paused' }[notice.status] || 'Stopped') + (notice.error ? ` — ${notice.error}` : '');
    card.append(Object.assign(document.createElement('strong'), { textContent: title }),
      typeof notice.guidance === 'string' && notice.guidance ? notice.guidance : 'To continue, write a new message in the chat.');
    // The server sends the full cause only to agent operators and installation administrators.
    if (typeof notice.detail === 'string' && notice.detail) card.append(Object.assign(document.createElement('p'), { textContent: `Administrator detail: ${notice.detail}` }));
    row.append(card);
    return row;
  }
  row.append(Object.assign(document.createElement('span'), { textContent: typeof message.content === 'string' ? message.content : JSON.stringify(message.content) }));
  return row;
}

/* Agent text is Markdown when the page has marked and DOMPurify (chat/session/session.js loads
   them); everything else, and Markdown without them, is plain text with its line breaks. */
function fillBubble(bubble, role, text) {
  if (role === 'agent' && window.marked?.parse && window.DOMPurify?.sanitize) {
    bubble.classList.add('bubble-md');
    bubble.innerHTML = window.DOMPurify.sanitize(window.marked.parse(String(text), { gfm: true, breaks: true }));
    for (const link of bubble.querySelectorAll('a[href]')) { link.target = '_blank'; link.rel = 'noopener noreferrer'; }
    return;
  }
  bubble.textContent = String(text);
}
