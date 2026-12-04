// Context summary: a ring in the composer that fills with the share of the model's context the
// session has used. Used and ceiling come from the newest run's context_summary (envelope_bytes
// of max_bytes), which the session snapshot carries on every chat:runs event. The composer
// rebuilds its buttons when it switches idle/active, so the last reading is kept at module level.

import { contextTokens } from '../../gutter/more-menu.js';

const RADIUS = 8;
const CIRCUMFERENCE = 2 * Math.PI * RADIUS;

let reading = null;
let listening = false;

/** The newest run's measured context as { fraction, text }, or null when no run measured it. */
function readingOf(runs) {
  const run = (runs || []).find((candidate) => candidate?.context_summary?.max_bytes > 0);
  const context = run?.context_summary;
  if (!context) return null;
  const fraction = Math.min(1, context.envelope_bytes / context.max_bytes);
  const used = contextTokens(context.envelope_bytes, run).toLocaleString();
  const total = contextTokens(context.max_bytes, run).toLocaleString();
  return { fraction, text: `Context used: ${Math.round(fraction * 100)}% (${used} of ${total} tokens)` };
}

function paint(button) {
  const fraction = reading?.fraction || 0;
  button.querySelector('.context-ring-fill').style.strokeDashoffset = String(CIRCUMFERENCE * (1 - fraction));
  button.classList.toggle('is-high', fraction >= 0.9);
  const text = reading?.text || 'Context used: not measured yet';
  button.title = text;
  button.setAttribute('aria-label', text);
}

function listen() {
  if (listening) return;
  listening = true;
  document.addEventListener('chat:runs', (event) => {
    reading = readingOf(event.detail?.runs);
    for (const button of document.querySelectorAll('.composer-btn-context-summary')) paint(button);
  });
}

export function create() {
  listen();
  const button = document.createElement('button');
  button.type = 'button';
  button.className = 'composer-btn composer-btn-context-summary';
  button.innerHTML = `<svg viewBox="0 0 20 20" width="20" height="20" aria-hidden="true">
    <circle class="context-ring-track" cx="10" cy="10" r="${RADIUS}"/>
    <circle class="context-ring-fill" cx="10" cy="10" r="${RADIUS}" stroke-dasharray="${CIRCUMFERENCE}" stroke-dashoffset="${CIRCUMFERENCE}" transform="rotate(-90 10 10)"/>
  </svg>`;
  paint(button);
  return button;
}
