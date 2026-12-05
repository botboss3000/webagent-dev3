// Context summary: a ring in the composer that fills with the share of the model's context the
// session has used. Used and ceiling come from the newest run's context_summary (envelope_bytes
// of max_bytes), which the session snapshot carries on every chat:runs event. The composer
// rebuilds its buttons when it switches idle/active, so the last runs are kept at module level
// and read only when a ring is on screen.
//
// Pressing the ring opens a popover with the newest call's context in request order (tool
// schemas, the instructions' parts, the history's summary blocks, kept rows and verbatim tail,
// the call-only guidance message, then the output reserve) and a Compact now button. That
// layout is fetched from the session's usage endpoint only when the panel opens.

import { contextTokens } from '../../gutter/more-menu.js';
import { limitsText } from '../../core/activity.js';
import { openPopover } from '../../../components/popover/popover.js';
import { backAnswered, pushBackHandler } from '../../../shell/history-back.js';

const CSS = new URL('./context-summary.css', import.meta.url).href;
const RADIUS = 8;
const CIRCUMFERENCE = 2 * Math.PI * RADIUS;

const LABELS = {
  tools: 'Tool definitions',
  prompt: 'Prompt',
  ability_guidance: 'Ability guidance',
  skills: 'Skills',
  main_notes: 'Main Notes',
  task_list: 'Task list',
  skill_menu: 'Skill menu',
  other: 'Other instructions',
  summary: 'Summary block',
  skill: 'Loaded skills',
  mode: 'Execution mode',
  history: 'Conversation',
  per_step: 'This step’s guidance',
  reserved: 'Reserved for response',
};

let runs = [];
let listening = false;
let panel = null;

/** The newest run's measured context as { fraction, text }, or null when no run measured it. */
function readingOf() {
  const run = runs.find((candidate) => candidate?.context_summary?.max_bytes > 0);
  const context = run?.context_summary;
  if (!context) return null;
  const fraction = Math.min(1, context.envelope_bytes / context.max_bytes);
  const used = contextTokens(context.envelope_bytes, run).toLocaleString();
  const total = contextTokens(context.max_bytes, run).toLocaleString();
  return { fraction, text: `Context used: ${Math.round(fraction * 100)}% (${used} of ${total} tokens)` };
}

function paint(button, reading = readingOf()) {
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
    runs = event.detail?.runs || [];
    // Only rings on screen (the active composer) are painted; nothing is computed otherwise.
    const buttons = document.querySelectorAll('.composer-btn-context-summary');
    if (!buttons.length) return;
    const reading = readingOf();
    for (const button of buttons) paint(button, reading);
  });
}

/** Scales `parts` so their byte sizes add up to `total` (part sizes are before JSON escaping). */
function scaled(parts, total) {
  const sum = parts.reduce((all, part) => all + part.bytes, 0);
  if (!sum || !(total > 0)) return parts;
  return parts.map((part) => ({ ...part, bytes: part.bytes * total / sum }));
}

/** The call's context as ordered { kind, label, tokens, folded, group } segments. */
function segmentsOf(layout, run) {
  const tokens = (bytes) => contextTokens(bytes, run);
  const ahead = 'Ahead of the history';
  const out = [{ kind: 'tools', label: LABELS.tools, tokens: tokens(layout.schemas_bytes), group: ahead }];
  for (const part of scaled(layout.instructions, layout.instruction_bytes)) {
    out.push({ kind: part.kind, label: LABELS[part.kind] || part.kind, tokens: tokens(part.bytes), group: ahead });
  }
  const perStep = layout.per_step_bytes || 0;
  let block = 0;
  for (const part of scaled(layout.history, (layout.history_bytes || 0) - perStep)) {
    const folded = !part.tail;
    let label = LABELS[part.kind] || part.kind;
    if (part.kind === 'summary') label = `${label} B${++block}`;
    else if (folded) label = `Kept: ${label.toLowerCase()}`;
    out.push({ kind: part.kind, label, tokens: tokens(part.bytes), folded, group: folded ? 'Compacted history' : 'Recent history (word for word)' });
  }
  if (perStep > 0) out.push({ kind: 'per_step', label: LABELS.per_step, tokens: tokens(perStep), group: 'After the history' });
  return out.filter((segment) => segment.tokens > 0);
}

function percent(value, total) {
  const share = value / total * 100;
  return share < 0.1 ? '<0.1%' : `${share.toFixed(1)}%`;
}

function render(content, data) {
  content.replaceChildren();
  const run = data?.latest;
  const layout = run?.context_layout;
  const controls = run?.context_controls || {};
  const head = document.createElement('div');
  head.className = 'context-panel-head';
  content.append(head);
  // The provider account's limits as of the newest call, when its provider reports them.
  const limits = limitsText(run?.limits, { long: true });
  if (limits.length) {
    const block = document.createElement('div');
    block.className = 'context-panel-limits';
    block.setAttribute('aria-label', 'Provider limits');
    for (const line of limits) {
      const row = document.createElement('div');
      row.textContent = line;
      block.append(row);
    }
    content.append(block);
  }
  if (!layout) {
    head.textContent = 'The context is measured at the agent’s next model call.';
    return;
  }
  const segments = segmentsOf(layout, run);
  const used = segments.reduce((all, segment) => all + segment.tokens, 0);
  const reserved = controls.output_reserve_tokens || 0;
  const window = controls.context_tokens || (contextTokens(run.context_summary?.max_bytes || 0, run) + reserved) || used;
  head.innerHTML = '<span class="context-panel-title">Context</span><span class="context-panel-total"></span>';
  head.querySelector('.context-panel-total').textContent = `${used.toLocaleString()} / ${window.toLocaleString()} tokens · ${percent(used, window)}`;

  const bar = document.createElement('div');
  bar.className = 'context-bar';
  bar.setAttribute('role', 'img');
  bar.setAttribute('aria-label', `Context used ${percent(used, window)}, ${reserved.toLocaleString()} tokens reserved for the response`);
  const piece = (kind, folded, value, label) => {
    const span = document.createElement('span');
    span.className = `context-seg is-${kind}${folded ? ' is-folded' : ''}`;
    span.style.flexBasis = `${value / window * 100}%`;
    span.title = `${label}: ${Math.round(value).toLocaleString()} tokens`;
    bar.append(span);
    return span;
  };
  for (const segment of segments) piece(segment.kind, segment.folded, segment.tokens, segment.label);
  if (reserved) piece('reserved', false, reserved, LABELS.reserved).style.marginLeft = 'auto';
  content.append(bar);

  const list = document.createElement('div');
  list.className = 'context-legend';
  let group = '';
  const heading = (text) => list.append(Object.assign(document.createElement('div'), { className: 'context-legend-group', textContent: text }));
  const row = (kind, label, value, folded) => {
    const line = document.createElement('div');
    line.className = 'context-legend-row';
    line.innerHTML = '<span></span><span class="context-legend-label"></span><span class="context-legend-value"></span><span class="context-legend-share"></span>';
    line.firstChild.className = `context-swatch is-${kind}${folded ? ' is-folded' : ''}`;
    line.querySelector('.context-legend-label').textContent = label;
    line.querySelector('.context-legend-value').textContent = Math.round(value).toLocaleString();
    line.querySelector('.context-legend-share').textContent = percent(value, window);
    list.append(line);
  };
  for (const segment of segments) {
    if (segment.group !== group) heading(group = segment.group);
    row(segment.kind, segment.label, segment.tokens, segment.folded);
  }
  if (reserved) {
    heading('Not yet used');
    row('reserved', LABELS.reserved, reserved);
  }
  content.append(list);
}

async function compactNow(surface, action) {
  const client = surface?.chatClient;
  const session = surface?.dataset.session;
  if (!client || !session) return;
  action.disabled = true;
  action.textContent = 'Compacting…';
  let message = '';
  try {
    const reply = await client.compact(session, { client_request_id: crypto.randomUUID() });
    if (reply?.status === 'nothing_to_fold') message = reply.notice || 'Nothing to compact yet.';
    else if (reply?.status === 'scheduled') message = 'Compaction starts at the agent’s next model call.';
  } catch (error) {
    message = error.message;
  }
  panel?.close();
  if (message) surface.dispatchEvent(new CustomEvent('chat:note', { bubbles: true, detail: { message } }));
}

async function open(button) {
  if (panel) return panel.close();
  const surface = button.closest('[data-session]');
  const client = surface?.chatClient;
  const session = surface?.dataset.session;
  if (!client || !session) return;
  const host = button.closest('#composer') || button.closest('.composer-surface')?.parentElement || button.parentElement;
  const wrap = document.createElement('div');
  wrap.className = 'context-panel';
  const content = document.createElement('div');
  content.className = 'context-panel-body';
  content.textContent = 'Loading…';
  const action = document.createElement('button');
  action.type = 'button';
  action.className = 'context-compact';
  action.textContent = 'Compact now';
  action.addEventListener('click', () => void compactNow(surface, action));
  wrap.append(content, action);
  host.setAttribute('data-hold-active', '');
  // The phone's back press closes the panel before it leaves the chat.
  let releaseBack = null;
  panel = openPopover({
    anchor: button, content: wrap, label: 'Context', width: 360,
    onClose: () => {
      host.removeAttribute('data-hold-active');
      panel = null;
      const back = releaseBack;
      releaseBack = null;
      back?.();
    },
  });
  if (backAnswered()) releaseBack = pushBackHandler(() => { releaseBack = null; panel?.close(); return true; });
  try {
    render(content, await client.usage(session));
  } catch (error) {
    content.textContent = `Could not read the context: ${error.message}`;
  }
}

export function create() {
  listen();
  if (!document.querySelector(`link[href="${CSS}"]`)) document.head.append(Object.assign(document.createElement('link'), { rel: 'stylesheet', href: CSS }));
  const button = document.createElement('button');
  button.type = 'button';
  button.className = 'composer-btn composer-btn-context-summary';
  button.setAttribute('aria-haspopup', 'dialog');
  button.setAttribute('aria-expanded', 'false');
  button.innerHTML = `<svg viewBox="0 0 20 20" width="20" height="20" aria-hidden="true">
    <circle class="context-ring-track" cx="10" cy="10" r="${RADIUS}"/>
    <circle class="context-ring-fill" cx="10" cy="10" r="${RADIUS}" stroke-dasharray="${CIRCUMFERENCE}" stroke-dashoffset="${CIRCUMFERENCE}" transform="rotate(-90 10 10)"/>
  </svg>`;
  button.addEventListener('click', () => void open(button));
  paint(button);
  return button;
}
