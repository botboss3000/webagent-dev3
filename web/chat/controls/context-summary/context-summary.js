// Context summary: the ring around the Chat options avatar, filled with the share of the model's
// context the session has used, and the context row the Chat options panel opens into details.
// Used comes from the newest run's context_summary (envelope_bytes) and the total from its
// model's ceiling (context_controls.context_tokens), which the session snapshot carries on every
// chat:runs event. The composer rebuilds
// its buttons when it switches idle/active, so the last runs are kept at module level and read
// only when a ring is on screen.
//
// The panel section shows the newest call's context in request order (tool schemas, the
// instructions' parts, the history's summary blocks, kept rows and verbatim tail, the call-only
// guidance message, then the output reserve) and a Compact now button. That layout is fetched
// from the session's usage endpoint only when the panel opens.

import { icon } from '../../../components/icon/icon.js';
import { contextCeiling, contextTokens } from '../../gutter/more-menu.js';
import { limitsText } from '../../core/activity.js';
import { optionRow } from '../chat-options/panel.js';

const CSS = new URL('./context-summary.css', import.meta.url).href;
const AVATAR_SIZE = 24;
const RING_GAP = 3;
const RING_STROKE = 2;
const RING_RADIUS = AVATAR_SIZE / 2 + RING_GAP + RING_STROKE / 2;
const RING_BOX = 2 * (RING_RADIUS + RING_STROKE / 2);
const RING_CENTER = RING_BOX / 2;
const CIRCUMFERENCE = 2 * Math.PI * RING_RADIUS;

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

function attachStyles() {
  if (!document.querySelector(`link[href="${CSS}"]`)) document.head.append(Object.assign(document.createElement('link'), { rel: 'stylesheet', href: CSS }));
}

/** The newest run's measured context as { fraction, text }, or null when no run measured it. */
function readingOf() {
  const run = runs.find((candidate) => candidate?.context_summary?.max_bytes > 0);
  const context = run?.context_summary;
  if (!context) return null;
  // Against the model's ceiling, the most one call may hold.
  const ceiling = contextCeiling(run);
  const usedTokens = contextTokens(context.envelope_bytes, run);
  const fraction = Math.min(1, usedTokens / Math.max(1, ceiling));
  const used = usedTokens.toLocaleString();
  const total = ceiling.toLocaleString();
  return { fraction, text: `Context used: ${Math.round(fraction * 100)}% (${used} of ${total} tokens)` };
}

/** Paints one Chat options button's context ring and its accessible wording. */
function paint(button, reading = readingOf()) {
  const fill = button.querySelector('.context-ring-fill');
  if (!fill) return;
  const fraction = reading?.fraction || 0;
  fill.style.strokeDashoffset = String(CIRCUMFERENCE * (1 - fraction));
  button.classList.toggle('is-high', fraction >= 0.9);
  // Only the used arc is drawn: with nothing measured or nothing used, no ring shows at all.
  button.classList.toggle('is-empty', !(fraction > 0));
  const text = reading?.text || 'Context used: not measured yet';
  button.setAttribute('aria-label', `Chat options. ${text}`);
  button.title = `Chat options. ${text}`;
}

function listen() {
  if (listening) return;
  listening = true;
  document.addEventListener('chat:runs', (event) => {
    runs = event.detail?.runs || [];
    // Only this surface's rings are painted; nothing is computed when none is on screen.
    const root = event.target instanceof Element ? event.target : document;
    const buttons = root.querySelectorAll('.composer-btn-chat-options');
    if (!buttons.length) return;
    const reading = readingOf();
    for (const button of buttons) paint(button, reading);
  });
}

/** The ring the Chat options button carries around its avatar. */
export function contextRing() {
  attachStyles();
  listen();
  const ns = 'http://www.w3.org/2000/svg';
  const svg = document.createElementNS(ns, 'svg');
  svg.setAttribute('class', 'context-ring');
  svg.setAttribute('viewBox', `0 0 ${RING_BOX} ${RING_BOX}`);
  svg.setAttribute('width', String(RING_BOX));
  svg.setAttribute('height', String(RING_BOX));
  svg.setAttribute('aria-hidden', 'true');
  const rotate = document.createElementNS(ns, 'g');
  rotate.setAttribute('class', 'context-ring-rotate');
  const fill = document.createElementNS(ns, 'circle');
  fill.setAttribute('class', 'context-ring-fill');
  fill.setAttribute('cx', String(RING_CENTER));
  fill.setAttribute('cy', String(RING_CENTER));
  fill.setAttribute('r', String(RING_RADIUS));
  fill.setAttribute('stroke-dasharray', String(CIRCUMFERENCE));
  fill.setAttribute('stroke-dashoffset', String(CIRCUMFERENCE));
  fill.setAttribute('transform', `rotate(-90 ${RING_CENTER} ${RING_CENTER})`);
  rotate.append(fill);
  svg.append(rotate);
  return svg;
}

/** Repaints one Chat options button's ring now (a new avatar, or a config reload). */
export function paintContextRing(button) {
  paint(button);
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

/** The newest call's layout as segments and the used/window totals shown in the row and head. */
function sizeOf(data) {
  const run = data?.latest;
  const layout = run?.context_layout;
  if (!layout) return null;
  const controls = run?.context_controls || {};
  const segments = segmentsOf(layout, run);
  const used = segments.reduce((all, segment) => all + segment.tokens, 0);
  const reserved = controls.output_reserve_tokens || 0;
  const window = controls.context_tokens || (contextTokens(run.context_summary?.max_bytes || 0, run) + reserved) || used;
  return { segments, used, reserved, window };
}

/* Fills the pinned header (title, total and bar) and the scrolling body (limits and legend). */
function render(top, content, data) {
  top.replaceChildren();
  content.replaceChildren();
  const run = data?.latest;
  const layout = run?.context_layout;
  const head = document.createElement('div');
  head.className = 'context-panel-head';
  top.append(head);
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
  const { segments, used, reserved, window } = sizeOf(data);
  head.innerHTML = '<span class="context-panel-title">Context</span><span class="context-panel-total"></span>';
  head.querySelector('.context-panel-total').textContent = `${used.toLocaleString()} / ${window.toLocaleString()} tokens · ${percent(used, window)}`;

  const bar = document.createElement('div');
  bar.className = 'context-bar';
  bar.setAttribute('role', 'img');
  bar.setAttribute('aria-label', `Context used ${percent(used, window)}, ${reserved.toLocaleString()} tokens reserved for the response`);
  // The bar spans only the used context, so small sections stay visible.
  const scale = used || 1;
  const piece = (kind, folded, value, label) => {
    const span = document.createElement('span');
    span.className = `context-seg is-${kind}${folded ? ' is-folded' : ''}`;
    span.style.flexBasis = `${value / scale * 100}%`;
    span.title = `${label}: ${Math.round(value).toLocaleString()} tokens`;
    bar.append(span);
    return span;
  };
  for (const segment of segments) piece(segment.kind, segment.folded, segment.tokens, segment.label);
  top.append(bar);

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

/* Compacts now, with `focus` as the note `/compact <focus>` would carry. */
async function compactNow(context, action, focus = '') {
  const client = context.client;
  const session = context.session;
  if (!client || !session) return;
  action.disabled = true;
  action.textContent = 'Compacting…';
  let message = '';
  try {
    const body = { client_request_id: crypto.randomUUID() };
    if (focus.trim()) body.focus = focus.trim();
    const reply = await client.compact(session, body);
    if (reply?.status === 'nothing_to_fold') message = reply.notice || 'Nothing to compact yet.';
    else if (reply?.status === 'scheduled') message = 'Compaction starts at the agent’s next model call.';
  } catch (error) {
    message = error.message;
  }
  context.close();
  if (message) context.note(message);
}

async function fill(top, content, foot, usage) {
  const data = await usage;
  if (!data) {
    top.textContent = 'Context details appear once a session is open.';
    foot.hidden = true;
    return;
  }
  try {
    render(top, content, data);
  } catch (error) {
    top.textContent = `Could not read the context: ${error.message}`;
    foot.hidden = true;
  }
}

/* The footer's pencil: a tap grows it across the footer into a note composer (up to three rows,
   then it scrolls) with the pencil, now its send button, at the right. Enter or the pencil sends
   Compact now with the note, Shift+Enter adds a line; while empty, any press elsewhere in the panel
   folds it back into the pencil beside Compact now. */
function noteButton(context, foot, action) {
  const form = document.createElement('form');
  form.className = 'context-note-form';
  const field = document.createElement('textarea');
  field.className = 'context-note-field';
  field.rows = 1;
  field.placeholder = 'Summary requirements';
  field.setAttribute('aria-label', 'Compaction note');
  field.tabIndex = -1;
  const pencil = document.createElement('button');
  pencil.type = 'button';
  pencil.className = 'context-note';
  pencil.innerHTML = icon('pencil', 18);
  form.append(field, pencil);
  const label = (text) => { pencil.setAttribute('aria-label', text); pencil.title = text; };
  label('Compact with a note');
  const writing = () => foot.classList.contains('is-writing');
  const grow = () => { field.style.height = 'auto'; field.style.height = `${field.scrollHeight}px`; };
  let panel = null;
  const outside = (event) => {
    if (!form.contains(event.target) && !field.value.trim()) fold();
  };
  const fold = () => {
    foot.classList.remove('is-writing');
    field.value = '';
    field.tabIndex = -1;
    // Back to the CSS one-row height: measuring now, at zero width, would wrap the placeholder tall.
    field.style.height = '';
    field.blur();
    label('Compact with a note');
    panel?.removeEventListener('pointerdown', outside, true);
  };
  pencil.addEventListener('click', () => {
    if (writing()) { if (field.value.trim()) form.requestSubmit(); else field.focus(); return; }
    foot.classList.add('is-writing');
    field.tabIndex = 0;
    label('Compact with this note');
    field.focus();
    panel = foot.closest('.context-panel');
    panel?.addEventListener('pointerdown', outside, true);
  });
  field.addEventListener('input', grow);
  field.addEventListener('keydown', (event) => {
    if (event.key === 'Enter' && !event.shiftKey && !event.isComposing) { event.preventDefault(); form.requestSubmit(); }
  });
  field.addEventListener('blur', () => setTimeout(() => {
    if (writing() && !field.value.trim() && !form.contains(document.activeElement)) fold();
  }, 0));
  form.addEventListener('submit', (event) => {
    event.preventDefault();
    if (!field.value.trim()) return;
    pencil.disabled = true;
    field.readOnly = true;
    void compactNow(context, action, field.value);
  });
  return form;
}

/* Wraps the scrolling body with top and bottom edge fades and chevrons shown only while more
   content lies past that edge; a chevron tap scrolls most of a page that way. */
function scrollEdges(content) {
  const box = document.createElement('div');
  box.className = 'context-panel-scroll';
  const chevron = (side) => {
    const button = document.createElement('button');
    button.type = 'button';
    button.className = `context-scroll-chev is-${side}`;
    button.setAttribute('aria-label', side === 'up' ? 'Scroll up' : 'Scroll down');
    button.innerHTML = icon('chevron', 18);
    button.addEventListener('click', () => {
      const step = Math.max(40, content.clientHeight * 0.8);
      content.scrollBy({ top: side === 'up' ? -step : step, behavior: 'smooth' });
    });
    return button;
  };
  box.append(content, chevron('up'), chevron('down'));
  const update = () => {
    const rest = content.scrollHeight - content.clientHeight - content.scrollTop;
    box.classList.toggle('can-scroll-up', content.scrollTop > 1);
    box.classList.toggle('can-scroll-down', rest > 1);
  };
  content.addEventListener('scroll', update, { passive: true });
  new ResizeObserver(update).observe(content);
  new MutationObserver(update).observe(content, { childList: true, subtree: true });
  return box;
}

/** The detail view: a pinned header with the bar, the scrolling legend and a pinned Compact now footer. */
function contextView(context, usage) {
  const wrap = document.createElement('section');
  wrap.className = 'context-panel';
  const top = document.createElement('header');
  top.className = 'context-panel-top';
  top.textContent = 'Loading…';
  const content = document.createElement('div');
  content.className = 'context-panel-body';
  const foot = document.createElement('footer');
  foot.className = 'context-panel-foot';
  const action = document.createElement('button');
  action.type = 'button';
  action.className = 'context-compact';
  action.textContent = 'Compact now';
  action.addEventListener('click', () => void compactNow(context, action));
  foot.append(noteButton(context, foot, action), action);
  wrap.append(top, scrollEdges(content), foot);
  void fill(top, content, foot, usage);
  return wrap;
}

/** The panel row: the context total; a tap opens the layout, legend and Compact now. */
export async function panelItem(context) {
  attachStyles();
  const usage = context.client?.usage && context.session
    ? context.client.usage(context.session).catch(() => null)
    : Promise.resolve(null);
  const row = optionRow({
    glyph: icon('gauge', 18),
    label: 'Context',
    value: '',
    chevron: true,
    onClick: () => context.push('Context', contextView(context, usage), { back: false }),
  });
  void usage.then((data) => {
    const size = sizeOf(data);
    if (size) row.querySelector('.chat-options-row-value').textContent = `${size.used.toLocaleString()}/${size.window.toLocaleString()}`;
  });
  return row;
}