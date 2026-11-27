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
.bubble-row-user { justify-content: flex-end; }
.bubble-row-agent { justify-content: flex-start; }
.bubble { padding: var(--bubble-pad); border-radius: var(--bubble-radius);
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

/* Mounts the bubbles into the transcript container the chat partial provides. */
// The bubble surfaces used when chat-messages.json cannot be read, so bubbles keep their fill.
const BUILT_IN = {
  common: {
    user: { surface: { style: 'plain', fill: 'accent', ink: 'auto' } },
    agent: { surface: { style: 'plain', fill: 'tint', ink: 'auto' } },
  },
};

export async function mountMessages(host, profile = 'desktop') {
  if (!host || host.dataset.mounted === 'yes') return host;
  injectStyles();
  let config = null;
  try {
    const response = await fetch(CONFIG, { headers: { accept: 'application/json' } });
    if (response.ok) config = await response.json();
    else console.warn(`messages: ${CONFIG} answered ${response.status}; using the built-in surfaces`);
  } catch (error) {
    console.warn(`messages: ${CONFIG} unreadable; using the built-in surfaces`, error);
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
  // The rows go into the transcript's inner list, which carries the column gap.
  const list = host.querySelector('.chat-messages-inner') || host;
  list.replaceChildren();
  for (const message of SAMPLES) {
    const side = (message.role === 'user' ? spec.user : spec.agent) || {};
    const row = document.createElement('div');
    row.className = `bubble-row bubble-row-${message.role}`;
    const bubble = document.createElement('div');
    bubble.className = `bubble bubble-${message.role}`;
    if (typeof side.max_width_pct === 'number') bubble.style.maxWidth = `${side.max_width_pct}%`;
    if (paintSurface && side.surface) paintSurface(bubble, side.surface);
    bubble.textContent = message.text;
    row.append(bubble);
    list.append(row);
  }
  host.dataset.mounted = 'yes';
  return host;
}
