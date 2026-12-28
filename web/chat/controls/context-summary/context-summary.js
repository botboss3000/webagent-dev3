// Context summary: the ring around the Chat options avatar, filled with the share of the
// compaction trigger the session has used, and the context row the Chat options panel opens into
// details. Used comes from the newest run's context_summary (envelope_bytes) and the total from
// that call's resolved trigger (context_controls.trigger_tokens: the actual model's trigger,
// recalculated for a model with a lower limit), which the session snapshot carries on every
// chat:runs event. The composer rebuilds
// its buttons when it switches idle/active, so the last runs are kept at module level and read
// only when a ring is on screen.
//
// The panel section shows the newest call's context in request order (tool schemas, the
// instructions' parts, the history's summary blocks, kept rows and verbatim tail, the call-only
// guidance message, then the output reserve) and a Compact now button. That layout is fetched
// from the session's usage endpoint only when the panel opens. Above the button, Compaction
// details opens what a fold could summarize now and the settings behind folds, and a status
// line follows a fold started here with the activity group's own row for it.

import { icon } from '../../../components/icon/icon.js';
import { createButton } from '../../../components/button/button.js';
import { createControlPanel } from '../../../components/control-popover-panel/control-popover-panel.js';
import { createExpandingComposer } from '../../../components/expanding-composer/expanding-composer.js';
import { contextCeiling, contextTokens } from '../../gutter/more-menu.js';
import { activityRows, limitsText } from '../../core/activity.js';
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

const RECENT = 'Recent history';

// The last runs of each session (a page can hold two chats), from its chat:runs events.
const runsBySession = new Map();
const runsOf = (session) => runsBySession.get(session || '') || [];
const sessionOf = (element) => element?.closest?.('[data-session]')?.dataset.session || '';
let listening = false;
// Compaction status lines following a fold; each is told of every runs update.
const followers = new Set();

function attachStyles() {
  if (!document.querySelector(`link[href="${CSS}"]`)) document.head.append(Object.assign(document.createElement('link'), { rel: 'stylesheet', href: CSS }));
}

/** The newest run's measured context as { fraction, text }, or null when no run measured it. */
function readingOf(session) {
  const run = runsOf(session).find((candidate) => candidate?.context_summary?.max_bytes > 0);
  const context = run?.context_summary;
  if (!context) return null;
  // Against the call's compaction trigger: where a background summary starts. The run's stored
  // trigger is already resolved for its model (a lower model limit pulls it down), so it is used
  // rather than the Model page setting; older runs without it fall back to the ceiling.
  const trigger = run?.context_controls?.trigger_tokens || contextCeiling(run);
  const usedTokens = contextTokens(context.envelope_bytes, run);
  const fraction = Math.min(1, usedTokens / Math.max(1, trigger));
  const used = usedTokens.toLocaleString();
  const total = trigger.toLocaleString();
  return { fraction, text: `Context used: ${Math.round(fraction * 100)}% of the compaction trigger (${used} of ${total} tokens)` };
}

/** Paints one Chat options button's context ring and its accessible wording. */
function paint(button, reading = readingOf(sessionOf(button))) {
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
    const root = event.target instanceof Element ? event.target : document;
    const session = sessionOf(root);
    runsBySession.set(session, event.detail?.runs || []);
    for (const follow of followers) follow();
    // Only this surface's rings are painted; nothing is computed when none is on screen.
    const buttons = root.querySelectorAll('.composer-btn-chat-options');
    if (!buttons.length) return;
    const reading = readingOf(session);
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
    // A merged block stands for several fold blocks: B1-15, and the next one is B16.
    if (part.kind === 'summary') {
      const first = block + 1;
      block += Math.max(1, part.blocks || 1);
      label = `${label} B${first}${block > first ? `-${block}` : ''}`;
    }
    else if (folded) label = `Kept: ${label.toLowerCase()}`;
    out.push({ kind: part.kind, label, tokens: tokens(part.bytes), folded, group: folded ? 'Compacted history' : RECENT });
  }
  if (perStep > 0) out.push({ kind: 'per_step', label: LABELS.per_step, tokens: tokens(perStep), group: 'After the history' });
  return out.filter((segment) => segment.tokens > 0);
}

/* Splits the word-for-word history at the cut Compact now would use: the newest part, the
   verbatim tail every fold keeps (the server's `kept_tokens`, scaled to the panel's measure),
   becomes `tail` segments labelled "(verbatim reserved)"; the older part stays as it is. */
function splitTail(segments, plan) {
  if (!plan?.can_cut || !(plan.history_tokens > 0)) return segments;
  const recent = segments.filter((segment) => segment.group === RECENT);
  const total = recent.reduce((all, segment) => all + segment.tokens, 0);
  let left = total * Math.min(1, (plan.kept_tokens ?? plan.history_tokens) / plan.history_tokens);
  const out = [];
  for (let i = segments.length - 1; i >= 0; i -= 1) {
    const segment = segments[i];
    if (segment.group !== RECENT || left <= 0) { out.unshift(segment); continue; }
    const kept = Math.min(left, segment.tokens);
    left -= kept;
    out.unshift({ ...segment, tokens: kept, tail: true, label: `${segment.label} (verbatim reserved)` });
    if (segment.tokens > kept) out.unshift({ ...segment, tokens: segment.tokens - kept });
  }
  return out.filter((segment) => segment.tokens > 0.5);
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
  const segments = splitTail(segmentsOf(layout, run), run?.compact);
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
  // The label names what the bar draws: the used context by section (no response reserve).
  const drawn = segments.map((segment) => `${segment.label} ${Math.round(segment.tokens).toLocaleString()}`);
  bar.setAttribute('aria-label', `Context used ${used.toLocaleString()} tokens, ${percent(used, window)} of the window: ${drawn.join(', ')}`);
  // The bar spans only the used context, so small sections stay visible.
  const scale = used || 1;
  const piece = (kind, folded, value, label, tail) => {
    const span = document.createElement('span');
    span.className = `context-seg is-${kind}${folded ? ' is-folded' : ''}${tail ? ' is-tail' : ''}`;
    span.style.flexBasis = `${value / scale * 100}%`;
    span.title = `${label}: ${Math.round(value).toLocaleString()} tokens`;
    bar.append(span);
    return span;
  };
  for (const segment of segments) piece(segment.kind, segment.folded, segment.tokens, segment.label, segment.tail);
  top.append(bar);

  const list = document.createElement('div');
  list.className = 'context-legend';
  let group = '';
  // Each heading carries its section's total, like "Ahead of the history: 17,473".
  const totals = new Map();
  for (const segment of segments) totals.set(segment.group, (totals.get(segment.group) || 0) + segment.tokens);
  const heading = (text, total) => list.append(Object.assign(document.createElement('div'),
    { className: 'context-legend-group', textContent: `${text}: ${Math.round(total).toLocaleString()}` }));
  const row = (kind, label, value, folded, tail) => {
    const line = document.createElement('div');
    line.className = 'context-legend-row';
    line.innerHTML = '<span></span><span class="context-legend-label"></span><span class="context-legend-value"></span><span class="context-legend-share"></span>';
    line.firstChild.className = `context-swatch is-${kind}${folded ? ' is-folded' : ''}${tail ? ' is-tail' : ''}`;
    line.querySelector('.context-legend-label').textContent = label;
    line.querySelector('.context-legend-value').textContent = Math.round(value).toLocaleString();
    line.querySelector('.context-legend-share').textContent = percent(value, window);
    list.append(line);
  };
  for (const segment of segments) {
    if (segment.group !== group) heading(group = segment.group, totals.get(segment.group));
    row(segment.kind, segment.label, segment.tokens, segment.folded, segment.tail);
  }
  if (reserved) {
    heading('Not yet used', reserved);
    row('reserved', LABELS.reserved, reserved);
  }
  content.append(list);
}

/* Compacts now, with `focus` as the note `/compact <focus>` would carry; `action` is the
   Compact now action button and `status` the line above it. The panel stays open, so its live
   refresh shows the fold. */
async function compactNow(context, action, status, focus = '') {
  const client = context.client;
  const session = context.session;
  if (!client || !session) return;
  action.element.disabled = true;
  action.setLabel('Compacting…');
  // The progress note says so at once, as the typed /compact does; the run's own phase follows.
  context.note('Compacting…');
  status.set('Compacting…');
  // A fold on an idle chat runs as a new run; on a running one, in that run.
  const before = runsOf(session)[0]?.id || '';
  let message = 'Compacting earlier context…';
  let follow = { after: before };
  try {
    const body = { client_request_id: crypto.randomUUID() };
    if (focus.trim()) body.focus = focus.trim();
    const reply = await client.compact(session, body);
    if (reply?.status === 'nothing_to_fold') {
      message = reply.notice || 'Nothing to compact yet.';
      follow = null;
    } else if (reply?.status === 'scheduled') {
      message = 'Compaction starts at the agent’s next model call.';
      follow = { run: before };
    }
  } catch (error) {
    message = error.message;
    follow = null;
  }
  action.setLabel('Compact now');
  action.element.disabled = false;
  if (message) context.note(message);
  status.set(message);
  if (follow) status.follow(follow);
}

/* The line above Compact now: what a fold asked for here is doing, then that fold's row as
   the activity group's mini transcript words it (activityRows over the run's log), until the
   fold ends or the panel closes. */
const FOLLOW_MS = 2000;
const FOLLOW_LIMIT_MS = 10 * 60 * 1000;
const ENDED = new Set(['completed', 'failed', 'cancelled', 'interrupted']);
const isFoldEvent = (event) => ['compaction_call', 'compaction_result', 'compaction_completed'].includes(event.kind)
  || (event.kind === 'pipeline' && event.payload?.step === 'compaction_end');
function compactStatus(context) {
  const line = document.createElement('div');
  line.className = 'context-compact-status';
  line.setAttribute('role', 'status');
  line.hidden = true;
  let stop = () => {};
  const set = (text) => {
    line.textContent = text || '';
    line.hidden = !text;
  };
  // `run` names the run that will fold; `after` the newest run before the click, so the fold's
  // own new run is the first newest run after it.
  const follow = ({ run = '', after = '' }) => {
    stop();
    const started = Date.now();
    const events = [];
    let id = run;
    let cursor = 0;
    let busy = false;
    const tick = async () => {
      if (!line.isConnected || Date.now() - started > FOLLOW_LIMIT_MS) { stop(); return; }
      const runs = runsOf(context.session);
      if (!id && runs[0]?.id && runs[0].id !== after) id = runs[0].id;
      if (busy || !id || !context.client?.runLogs) return;
      busy = true;
      try {
        for (;;) {
          const page = await context.client.runLogs(context.session, id, cursor);
          events.push(...(page?.events || []).filter(isFoldEvent));
          const next = page?.cursor ?? cursor;
          const more = page?.has_more && next !== cursor;
          cursor = next;
          if (!more) break;
        }
      } catch {
        return;
      } finally {
        busy = false;
      }
      if (!line.isConnected) return;
      const row = activityRows(events).filter((candidate) => candidate.category === 'compactions').at(-1);
      const state = runs.find((candidate) => candidate.id === id);
      if (row) {
        // A call row is done once its result joined it; a lone result row is done already.
        const done = !row.compaction || row.events.length > 1;
        set(done && row.text.startsWith('Compaction failed') ? row.text : `${row.label}${done ? '' : ' …'}`);
        if (done) stop();
      } else if (state?.phase === 'compacting') {
        set('Compacting earlier context…');
      } else if (ENDED.has(state?.status)) {
        set('The run ended without compacting.');
        stop();
      }
    };
    const timer = setInterval(tick, FOLLOW_MS);
    const onRuns = () => void tick();
    followers.add(onRuns);
    stop = () => {
      clearInterval(timer);
      followers.delete(onRuns);
    };
    void tick();
  };
  return { element: line, set, follow };
}

/* The Compaction details rows: what a fold could summarize now, then the settings that decide
   when and how folds run (the newest call's context_controls). */
function compactionFacts(data) {
  const controls = data?.latest?.context_controls || {};
  const size = sizeOf(data);
  const tokens = (value) => `${Math.round(value).toLocaleString()} tokens`;
  const now = [];
  const settings = [];
  if (size) {
    const verbatim = size.segments.filter((segment) => segment.group === RECENT).reduce((all, segment) => all + segment.tokens, 0);
    const blocks = size.segments.filter((segment) => segment.kind === 'summary');
    // The server plans the fold as Compact now would: history older than the verbatim tail,
    // up to the nearest cut point. Without its estimate, the panel's own measure stands in.
    const plan = data?.latest?.compact;
    if (plan) {
      now.push(['Compactable history', plan.can_cut ? tokens(plan.fold_tokens) : 'no cut point yet']);
      now.push(['Word-for-word history', tokens(plan.history_tokens)]);
      if (plan.can_cut && plan.kept_tokens != null) now.push(['Verbatim tail kept', tokens(plan.kept_tokens)]);
      now.push(['Compact now', plan.can_cut && plan.fold_tokens >= plan.min_fold_tokens
        ? 'ready' : `needs ${tokens(plan.min_fold_tokens)} or more`]);
    } else {
      now.push(['Compactable history', `about ${tokens(Math.max(0, verbatim - (controls.tail_tokens || 0)))}`]);
      now.push(['Word-for-word history', tokens(verbatim)]);
    }
    const blockTokens = blocks.reduce((all, segment) => all + segment.tokens, 0);
    now.push(['Summary blocks', blocks.length ? `${blocks.length} · ${tokens(blockTokens)}` : 'none yet']);
  }
  const add = (label, value, text = tokens) => { if (value > 0) settings.push([label, text(value)]); };
  add('Background summary starts (trigger)', controls.trigger_tokens);
  add('Run pauses to fold (ceiling)', controls.ceiling_tokens);
  if (controls.tail_percent > 0) {
    settings.push(['Verbatim tail (kept at least)', `${controls.tail_percent}% of ceiling, at least ${Math.round(controls.tail_floor_tokens || 0).toLocaleString()} → ${tokens(controls.tail_tokens || 0)}`]);
  } else add('Verbatim tail', controls.tail_tokens);
  add('Minimum fold', controls.min_fold_tokens);
  add('Summary block size', controls.summary_tokens, (value) => `up to ${tokens(value)}`);
  if (controls.merge_percent > 0) {
    settings.push(['Blocks merge past', `${controls.merge_percent}% of ceiling, at least ${Math.round(controls.merge_floor_tokens || 0).toLocaleString()} → ${tokens(controls.merge_tokens || 0)} together (3+ blocks)`]);
  } else add('Blocks merge past', controls.merge_tokens, (value) => `${tokens(value)} together (3+ blocks)`);
  if (controls.merge_tokens > 0) settings.push(['After a merge', '3 blocks: the older ones merged into 1, the newest 2 kept']);
  if (controls.summarizer) settings.push(['Summaries written by', controls.summarizer === 'self' ? 'the chat’s own model' : 'the Compaction model']);
  add('Reserved for response', controls.output_reserve_tokens);
  add('Model window', controls.context_tokens);
  return { now, settings };
}

/* The footer's Compaction details: a toggle that opens the facts above the status line. */
function compactionDetails() {
  const toggle = document.createElement('button');
  toggle.type = 'button';
  toggle.className = 'context-compact-toggle';
  toggle.dataset.press = 'wide';
  toggle.setAttribute('aria-expanded', 'false');
  toggle.innerHTML = `<span>Compaction details</span>${icon('chevron', 16)}`;
  toggle.hidden = true;
  const box = document.createElement('div');
  box.className = 'context-compact-details';
  box.id = `context-compact-details-${crypto.randomUUID()}`;
  box.hidden = true;
  toggle.setAttribute('aria-controls', box.id);
  toggle.addEventListener('click', () => {
    const open = box.hidden;
    box.hidden = !open;
    toggle.setAttribute('aria-expanded', String(open));
  });
  const update = (data) => {
    const { now, settings } = compactionFacts(data);
    box.replaceChildren();
    for (const [title, facts] of [['Now', now], ['Settings', settings]]) {
      if (!facts.length) continue;
      box.append(Object.assign(document.createElement('div'), { className: 'context-legend-group', textContent: title }));
      for (const [label, value] of facts) {
        const fact = document.createElement('div');
        fact.className = 'context-compact-fact';
        fact.append(Object.assign(document.createElement('span'), { textContent: label }), Object.assign(document.createElement('span'), { textContent: value }));
        box.append(fact);
      }
    }
    toggle.hidden = !box.childElementCount;
  };
  return { toggle, box, update };
}

async function fill(top, content, foot, usage, details) {
  const data = await usage;
  if (!data) {
    top.textContent = 'Context details appear once a session is open.';
    foot.hidden = true;
    return;
  }
  try {
    render(top, content, data);
    details.update(data);
  } catch (error) {
    top.textContent = `Could not read the context: ${error.message}`;
    foot.hidden = true;
  }
}

/* The footer's pencil: an expanding composer that grows across the footer, over Compact now, into
   a compaction note; sending it compacts now with the note. */
function noteButton(context, action, status) {
  const note = createExpandingComposer({
    iconHtml: icon('pencil', 18),
    label: 'Compact with a note',
    sendLabel: 'Compact with this note',
    placeholder: 'Summary requirements',
    fieldLabel: 'Compaction note',
    onSubmit: async (text) => {
      note.setBusy(true);
      await compactNow(context, action, status, text);
      note.fold();
    },
  });
  return note.element;
}

/* Wraps the scrolling body with top and bottom edge fades and chevrons shown only while more
   content lies past that edge; a chevron tap scrolls most of a page that way. On touch screens
   the browser's own bar is hidden (it flashed on every open) and a thumb shows only while the
   body scrolls, then fades; its length is the visible share of the body. */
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
  const thumb = document.createElement('span');
  thumb.className = 'context-scroll-thumb';
  box.append(content, thumb, chevron('up'), chevron('down'));
  const update = () => {
    const view = content.clientHeight;
    const full = content.scrollHeight;
    const rest = full - view - content.scrollTop;
    box.classList.toggle('can-scroll-up', content.scrollTop > 1);
    box.classList.toggle('can-scroll-down', rest > 1);
    const size = full > view + 1 ? Math.min(view, Math.max(24, view * view / full)) : 0;
    thumb.style.height = `${size}px`;
    thumb.style.transform = `translateY(${size ? (view - size) * content.scrollTop / (full - view) : 0}px)`;
  };
  let fade = 0;
  content.addEventListener('scroll', () => {
    update();
    box.classList.add('is-scrolling');
    clearTimeout(fade);
    fade = setTimeout(() => box.classList.remove('is-scrolling'), 700);
  }, { passive: true });
  new ResizeObserver(update).observe(content);
  new MutationObserver(update).observe(content, { childList: true, subtree: true });
  return box;
}

/** The detail view: a pinned header with the bar, the scrolling legend and a pinned footer with
    Compaction details, the compaction status line and Compact now. */
function contextView(context, usage) {
  // The shared panel shell (control-popover-panel): the bar pinned on top, the legend scrolling
  // between its own edge chevrons, Compact now pinned below.
  const panel = createControlPanel({ className: 'context-panel' });
  const wrap = panel.element;
  const top = panel.head;
  top.classList.add('context-panel-top');
  top.textContent = 'Loading…';
  const content = document.createElement('div');
  content.className = 'context-panel-body';
  const foot = panel.foot;
  foot.classList.add('context-panel-foot');
  const status = compactStatus(context);
  const details = compactionDetails();
  const action = createButton({ size: 'lg', label: 'Compact now', className: 'context-compact', onPress: () => void compactNow(context, action, status) });
  const actions = document.createElement('div');
  actions.className = 'context-panel-actions';
  actions.append(noteButton(context, action, status), action.element);
  foot.append(details.toggle, details.box, status.element, actions);
  panel.body.replaceWith(scrollEdges(content));
  void fill(top, content, foot, usage, details);
  live(wrap, context, top, content, foot, usage, details);
  return wrap;
}

/* While the view is open, redraw it whenever the session's context changes (new history,
   tool results, a fold), polling the usage read every few seconds; stops once it is closed. */
const LIVE_MS = 3000;
function live(wrap, context, top, content, foot, usage, details) {
  if (!context.client?.usage || !context.session) return;
  const keyOf = (data) => (data ? JSON.stringify(data.latest ?? data) : '');
  let last = '';
  void usage.then((data) => { last ||= keyOf(data); });
  let busy = false;
  const timer = setInterval(async () => {
    if (!wrap.isConnected) { clearInterval(timer); return; }
    if (busy || document.hidden) return;
    busy = true;
    try {
      const data = await context.client.usage(context.session).catch(() => null);
      const key = keyOf(data);
      if (data && key !== last && wrap.isConnected) {
        last = key;
        await fill(top, content, foot, Promise.resolve(data), details);
      }
    } finally {
      busy = false;
    }
  }, LIVE_MS);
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