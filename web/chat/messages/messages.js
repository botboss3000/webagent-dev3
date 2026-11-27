// Renders the transcript's bubbles from config/web/chat/chat-messages.json. The content is
// sample data today, so the two surfaces, radius and wrapping can be judged before any message
// arrives from the API; the shapes and the config path are the real ones.

const CONFIG = '/config/web/chat/chat-messages.json';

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
  list.replaceChildren();
  for (const message of SAMPLES) {
    const side = (message.role === 'user' ? spec.user : spec.agent) || {};
    const row = document.createElement('div');
    row.className = `bubble-row bubble-row-${message.role}`;
    const bubble = document.createElement('div');
    bubble.className = `bubble bubble-${message.role}`;
    if (typeof side.max_width_pct === 'number') bubble.style.maxWidth = `${side.max_width_pct}%`;
    if (typeof side.radius_px === 'number') bubble.style.setProperty('--bubble-radius', `${side.radius_px}px`);
    if (paintSurface) paintSurface(bubble, side.surface || BUBBLE_DEFAULT);
    bubble.textContent = message.text;
    row.append(bubble);
    list.append(row);
  }
  host.dataset.mounted = 'yes';
  return host;
}
