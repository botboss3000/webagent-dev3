'use strict';
// The agent Model page's Context compaction card as one universal slider. The agent sets one
// token ceiling and one output reservation here, for every model. The bar runs from 0 to that
// ceiling, smaller on the left and bigger on the right: the fixed context (instructions, skills
// and tools), summary blocks, older history and the verbatim tail up to the summary trigger; then
// what a call adds on top of the request: the output reservation (draggable) and the fixed
// safety margin; then, up to the ceiling, the room the conversation can still grow into while the
// background summary is written. Each region opens its settings and a one-line tooltip. The merge threshold, verbatim tail and summary trigger are shares of it, so one bar holds for every
// model whose own limit reaches the ceiling. On a model with a lower limit the
// ceiling drops to its limit and the shares are taken of that; exceptions(id) says so, and the models
// table shows it at that model's name, as it does problems(id), what would stop a publish. While
// there are any, a green arrow at a marker says which way moving it helps, and the note's Resolve button makes the
// smallest such moves (plan). Markers: verbatim tail, summary trigger and output
// reservation, labelled above the bar; summary blocks (merge threshold), labelled below it on one line
// with the ceiling, which is the bar's end. Picking a marker
// opens its settings under the bar; at rest only the bar shows. A drag or a field edits a local
// copy at once and saves the whole draft shortly after (draft.save).
// API: mountCompactionCard(host, draft, {canManage, onExceptions, onRows}) → {refresh, tint, flush, select, exceptions, problems}.
// onExceptions() is called whenever they may have changed, during a drag too; onRows() after Resolve changed a model's own trigger.
//
// The rules are the server's (`webagent_models::compaction::limits` and `Config::tail` /
// `merge_threshold`): a model's ceiling is its row's, else its automatic limit, held at the agent's, its output the
// agent's held at its maximum, its trigger a share of its ceiling stopped at its fold point,
// and the tail and merge threshold shares of its ceiling with a token floor and no cap. This
// card repeats them only to draw the bar and say what differs on a model; the draft view's limits are the
// record.

import { tipAnchor } from '../../../components/tooltip/tooltip.js';
import { createSwitch } from '../../../components/config-controls/config-controls.js';
import { requestTouchVibration } from '../../../components/vibrate/vibrate.js';

const CSS = new URL('./compaction-slider.css', import.meta.url).href;
const FOLD_PERCENT = 98;
// Code defaults behind the app file (draft.view().defaults normally supplies these).
const FALLBACK = {trigger_percent: 60, tail_percent: 15, tail_floor_tokens: 8000, summary_tokens: 8000,
  max_summary_tokens: 16384, summary_reserve_tokens: 12288, merge_percent: 15, merge_floor_tokens: 8000, min_fold_tokens: 8000,
  ceiling_tokens: 400000, output_tokens: 64000};
const KEEP_DEFAULT = {enabled: false, limit_minutes: 240, completed: true, needs_input: true, stopped: false, error: false};
const SAVE_DELAY = 350;
const LANE = 26, BAR_H = 26, KNOB = 9;   // KNOB: from a marker's middle to clear of its knob

const clamp = (v, lo, hi) => Math.max(lo, Math.min(hi, v));
const fmt = (n) => Math.round(n).toLocaleString();
const pct = (n) => parseFloat(n.toFixed(1)) + '%';
const short = (n) => n >= 1e6 ? parseFloat((n / 1e6).toFixed(2)) + 'M' : n >= 1000 ? parseFloat((n / 1000).toFixed(1)) + 'k' : String(Math.round(n));
const round = (n, step = 1000) => Math.round(n / step) * step;
const same = (a, b) => JSON.stringify(a ?? null) === JSON.stringify(b ?? null);
const clone = (v) => structuredClone(v ?? {});
const esc = (s) => String(s).replace(/[&<>"']/g, (c) => ({'&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;'}[c]));
const h = (tag, cls, text) => { const e = document.createElement(tag); if (cls) e.className = cls; if (text != null) e.textContent = text; return e; };

function attachStyles() {
  if (!document.querySelector(`link[href="${CSS}"]`)) document.head.append(Object.assign(document.createElement('link'), {rel: 'stylesheet', href: CSS}));
}

/** The slider Context compaction card. `draft` is the adapter's draft actions. */
export function mountCompactionCard(host, draft, {canManage, onExceptions = null, onRows = null}) {
  attachStyles();
  const disabled = !canManage;
  const el = h('section', 'mcs');
  el.setAttribute('aria-label', 'Context compaction');
  host.append(el);

  // ---- Local copy of the agent-wide settings the card edits. ----
  let local = {};
  let selected = null, timer = null, saving = null, dragging = false;
  const view = () => draft.view() || {};
  // A default the server leaves null (no model with a known window yet) takes the fallback.
  const defaults = () => ({...FALLBACK, ...Object.fromEntries(Object.entries(view().defaults || {}).filter(([, v]) => v != null))});
  const publishedC = () => view().published?.compaction || {};
  const models = () => (draft.roster()?.entry_ids || []).filter((id) => view().models?.[id]);
  const info = (id) => view().models?.[id] || {};
  const name = (id) => draft.modelName?.(id) || info(id).name || id;
  const pull = () => { local = clone(view().draft?.compaction); };
  const agent = (k) => local[k] ?? defaults()[k];
  // The room kept for a new summary: a larger block maximum with no reserve of its own raises it.
  const reserve = () => local.summary_reserve_tokens ?? Math.min(20480, Math.max(defaults().summary_reserve_tokens, local.max_summary_tokens ?? 0));
  const fixed = () => view().fixed_tokens || 0;
  // A model's own trigger that Resolve sets, by entry id, until it is saved.
  let ownTriggers = {};
  const rows = () => {
    const saved = view().draft?.roster?.compaction || {}, next = {...saved};
    for (const [id, trigger] of Object.entries(ownTriggers)) next[id] = {...saved[id], trigger_tokens: trigger};
    return next;
  };

  // ---- The agent's ceiling and output, the shares on the bar, and what they come to per model. ----
  const ceilingAll = () => agent('ceiling_tokens');
  // The largest output that still leaves the trigger at or below the fold point.
  const outputMax = () => { const C = ceilingAll(); return Math.max(1024, Math.min(C - 16384, Math.floor(C - C * agent('trigger_percent') / 100 / (FOLD_PERCENT / 100)))); };
  const outputAll = () => clamp(agent('output_tokens'), 1024, Math.max(1024, ceilingAll() - 16384));
  // Under the trigger must fit the instructions, the summaries up to their merge threshold, the
  // verbatim tail and one minimum fold. With less, a summary frees too little and the next one is
  // due right away. The markers stop where that is reached on the bar; `problems` checks each model.
  const shareTokens = (k) => Math.max(ceilingAll() * agent(k + '_percent') / 100, agent(k + '_floor_tokens'));
  function shareMax(k) {
    const C = ceilingAll(), left = C * shares().trigger / 100 - fixed() - shareTokens(k === 'tail' ? 'merge' : 'tail') - agent('min_fold_tokens');
    return clamp(Math.floor(Math.max(left, agent(k + '_floor_tokens')) / C * 100 + 1e-6), 1, 90);
  }
  function triggerMin() {
    const need = fixed() + shareTokens('merge') + shareTokens('tail') + agent('min_fold_tokens');
    return clamp(Math.ceil(need / ceilingAll() * 100 - 1e-6), 10, Math.max(10, Math.floor(shares().fold)));
  }
  function shares() {
    const C = ceilingAll(), O = outputAll(), out = O / C * 100, fold = (100 - out) * FOLD_PERCENT / 100;
    const trigger = Math.min(agent('trigger_percent'), fold);
    // The safety margin: the part of the room for input past the fold point.
    const margin = (100 - out) - fold;
    return {C, O, out, margin, room: Math.max(0, fold - trigger), fixed: Math.min(fixed() / C * 100, 100), input: 100 - out, fold, trigger: Math.min(agent('trigger_percent'), fold), tail: agent('tail_percent'), merge: agent('merge_percent')};
  }
  /** Proposed limits for one model: the agent's ceiling held at the model's limit, the agent's
   *  output held at the model's maximum output, every share taken of that ceiling. A row's own
   *  trigger still overrides the trigger share, then the Model Catalog's, held at the fold
   *  point once the agent sets its own ceiling or output. */
  function limits(id) {
    const m = info(id), row = rows()[id] || {};
    // A row's own ceiling replaces the automatic limit, up to the model's full one.
    const own = row.ceiling_tokens;
    const window = own == null ? m.context_tokens : Math.min(own, m.full_context_tokens || Infinity);
    const ceilingRaw = Math.min(ceilingAll(), window || Infinity);
    const output = Math.max(1024, Math.min(outputAll(), m.max_output_tokens ?? Infinity, m.catalog?.output_tokens ?? Infinity, ceilingRaw - 16384));
    // A published input limit holds the ceiling at that limit plus the output, as the server does.
    const ceiling = Math.min(ceilingRaw, m.max_input_tokens != null ? m.max_input_tokens + output : Infinity);
    const input = ceiling - output, S = shares();
    const fold = Math.floor(input * FOLD_PERCENT / 100);
    // The trigger share stops at the model's fold point (its limit minus the output reservation
    // and the 2% margin), so a smaller model starts its summary there instead.
    const triggerShare = Math.floor(ceiling * agent('trigger_percent') / 100);
    const agentLimits = own != null || local.ceiling_tokens != null || local.output_tokens != null;
    const catalogTrigger = m.catalog?.trigger_tokens;
    const inherited = catalogTrigger == null ? Math.min(triggerShare, fold) : agentLimits ? Math.min(catalogTrigger, fold) : catalogTrigger;
    const trigger = row.trigger_tokens ?? inherited;
    // Each share has a token minimum behind it: a small ceiling still keeps a useful tail and merge threshold.
    const tailRaw = Math.floor(ceiling * S.tail / 100), mergeRaw = Math.floor(ceiling * S.merge / 100);
    return {window, ceiling, ceilingReduced: ceiling < ceilingAll(), inputHeld: ceiling < ceilingRaw, output, outputReduced: output < outputAll(),
      input, fold, trigger, triggerShare, ownTrigger: row.trigger_tokens != null, triggerLowered: row.trigger_tokens == null && catalogTrigger == null && triggerShare > fold,
      tailRaw, tail: Math.max(tailRaw, agent('tail_floor_tokens')), mergeRaw, merge: Math.max(mergeRaw, agent('merge_floor_tokens'), 1)};
  }
  // What the fixed context and the summary reserve take of one request, as a run counts them: they are
  // kept at 4 bytes per token, and a model whose tokens hold fewer bytes needs more tokens for them.
  const keptTokens = (id) => Math.ceil((fixed() + reserve()) * 4 / (info(id).bytes_per_token || 2));
  // The publish checks, per model, on the proposed limits.
  function problems(id) {
    if (!models().includes(id)) return [];
    const L = limits(id), out = [];
    const floor = L.tail + agent('summary_tokens');
    if (L.trigger <= floor) out.push(`The summary trigger (${fmt(L.trigger)}) must be above the verbatim tail plus the summary allowance (${fmt(floor)}).`);
    else if (L.trigger > L.fold) out.push(`The summary trigger (${fmt(L.trigger)}) must not be above ${fmt(L.fold)}, where the run stops to fold.`);
    const needed = fixed() + floor + reserve() + L.output;
    const filled = fixed() + L.merge + L.tail + agent('min_fold_tokens');
    if (L.trigger > floor && L.trigger <= L.fold && filled > L.trigger) out.push(`Instructions, skills and tools (${fmt(fixed())}), the merge threshold (${fmt(L.merge)}), the verbatim tail (${fmt(L.tail)}) and the minimum fold (${fmt(agent('min_fold_tokens'))}) need ${fmt(filled)} tokens, more than its summary trigger of ${fmt(L.trigger)}. Lower the tail or the merge threshold, or raise ${L.ownTrigger ? 'the trigger set in this model’s own row' : 'the trigger'}.`);
    if (needed > L.ceiling) out.push(`Instructions, skills and tools (${fmt(fixed())}) plus the verbatim tail, summary allowance, summary reserve and output reservation need ${fmt(needed)} tokens, more than its ${fmt(L.ceiling)}-token ceiling.`);
    else if (keptTokens(id) >= L.input) out.push(`Instructions, skills and tools plus the summary reserve can take ${fmt(keptTokens(id))} tokens on this model, and one request holds ${fmt(L.input)}, so a chat could stop with an error. Lower the output reservation, raise the ceiling if it is below the model’s own limit, or turn off abilities the agent does not need.`);
    return out;
  }
  /** By how many tokens the models miss those checks, all together. A trigger past the fold point is not counted:
   *  only a model's own trigger gets there, and that is set in its row. */
  function shortage() {
    return models().reduce((sum, id) => { const s = lacks(id); return sum + s.trigger + s.ceiling; }, 0);
  }
  function lacks(id) {
    const L = limits(id), floor = L.tail + agent('summary_tokens');
    return {trigger: Math.max(0, floor + 1 - L.trigger, fixed() + L.merge + L.tail + agent('min_fold_tokens') - L.trigger),
      ceiling: Math.max(0, fixed() + floor + reserve() + L.output - L.ceiling, keptTokens(id) + 1 - L.input)};
  }
  /** The markers that help when moved, each with the way to move it: -1 left, 1 right. One that can't
   *  (the trigger, on a model with a trigger of its own) is left out. */
  function fixes() {
    const now = shortage(), was = local, out = {};
    if (!now) return out;
    for (const [key, def] of Object.entries(MARKERS)) {
      const {way, to} = def.fix();
      local = {...was, ...to};
      if (shortage() < now) out[key] = way;
      local = was;
    }
    return out;
  }

  /** The smallest moves that make a model fit: {set: agent settings, trigger: its own trigger or null}, or null
   *  when no such move does. The summaries and the tail shrink together, keeping their proportion; the output
   *  reservation goes down only for the ceiling's sake or when they can't shrink further, and to no less than 8,000. */
  function plan(id) {
    const was = local, triggers = ownTriggers;
    const step = {
      merge: () => { local.merge_percent = agent('merge_percent') - 1; return local.merge_percent >= 1; },
      tail: () => { local.tail_percent = agent('tail_percent') - 1; return local.tail_percent >= 1; },
      output: () => { local.output_tokens = Math.ceil(limits(id).output / 1000 - 1) * 1000; return local.output_tokens >= 8000; },
      trigger: () => { local.trigger_percent = agent('trigger_percent') + 1; return local.trigger_percent <= Math.floor(shares().fold); },
      own: () => {
        const L = limits(id);
        if (!L.ownTrigger || L.trigger + lacks(id).trigger > L.fold) return false;
        ownTriggers = {...ownTriggers, [id]: L.trigger + lacks(id).trigger};
        return true;
      },
    };
    const total = () => { const s = lacks(id); return s.trigger + s.ceiling; };
    const helps = (name) => {
      const before = total(), kept = local, own = ownTriggers;
      local = {...local};
      if (step[name]() && total() < before) return true;
      local = kept; ownTriggers = own;
      return false;
    };
    try {
      const L = limits(id);
      if (L.trigger > L.fold) ownTriggers = {...ownTriggers, [id]: L.fold};
      const merge = agent('merge_percent'), tail = agent('tail_percent');
      for (let left = 500; total() > 0; left--) {
        const shrink = agent('tail_percent') / tail > agent('merge_percent') / merge ? ['tail', 'merge'] : ['merge', 'tail'];
        if (!left || !(lacks(id).ceiling ? ['output', 'tail'] : [...shrink, 'output', 'trigger', 'own']).some(helps)) return null;
      }
      if (problems(id).length) return null;
      const set = Object.fromEntries(['merge_percent', 'tail_percent', 'trigger_percent', 'output_tokens'].filter((k) => !same(local[k], was[k])).map((k) => [k, local[k]]));
      return {set, trigger: ownTriggers[id] ?? null};
    } finally { local = was; ownTriggers = triggers; }
  }
  /** What Resolve will do, in a sentence or two. */
  function planText({set, trigger}) {
    const parts = [set.merge_percent != null && `Summaries to ${set.merge_percent}%`, set.tail_percent != null && `Tail to ${set.tail_percent}%`,
      set.trigger_percent != null && `Trigger to ${set.trigger_percent}%`, set.output_tokens != null && `Output to ${short(set.output_tokens)}`].filter(Boolean);
    const list = parts.length > 1 ? parts.slice(0, -1).join(', ') + ' and ' + parts.at(-1) : parts[0];
    return [list && `Sets ${list}, for all models.`, trigger != null && `Sets this model’s own trigger to ${fmt(trigger)}.`].filter(Boolean).join(' ');
  }
  function resolve(id) {
    const p = plan(id);
    if (!p || disabled) return;
    local = {...local, ...p.set};
    if (p.trigger != null) ownTriggers = {...ownTriggers, [id]: p.trigger};
    render();
    const saved = flush();
    if (p.trigger != null) saved?.then(() => onRows?.());
  }

  // ---- Saving: edits land locally at once; the whole draft saves after a short pause. ----
  function changed() { render(); schedule(); }
  function schedule() { clearTimeout(timer); timer = setTimeout(flush, SAVE_DELAY); }
  // Resolves once the edit is saved, or at once when there is none.
  function flush() {
    clearTimeout(timer); timer = null;
    const d = view().draft;
    const triggers = Object.entries(ownTriggers);
    if (!d || (same(d.compaction, local) && !triggers.length)) return saving;
    status.textContent = '';
    const next = structuredClone(d);
    next.compaction = clone(local);
    if (triggers.length) next.roster.compaction = clone(rows());
    const run = saving = Promise.resolve(draft.save(next)).catch((error) => { status.textContent = error?.message || 'Could not save.'; })
      .finally(() => { if (saving === run) { saving = null; ownTriggers = {}; if (!timer && !dragging) { pull(); render(); } } });
    return run;
  }
  const busy = () => timer != null || saving != null || dragging;
  function setAgent(k, v) { if (v == null) delete local[k]; else local[k] = v; changed(); }
  const keep = () => ({...KEEP_DEFAULT, ...(local.keep_alive || {})});
  // Back at the published values it is no change, so the draft gets the published setting (or none).
  const setKeep = (k, v) => {
    const next = {...keep(), [k]: v};
    if (!same(next, publishedKeep())) local.keep_alive = next;
    else if (publishedC().keep_alive) local.keep_alive = clone(publishedC().keep_alive);
    else delete local.keep_alive;
    changed();
  };

  // ---- Markers: positions and drags in percent of the ceiling. ----
  // `fix`: which way a marker moves to make room for what must fit, and its setting at the far end of that way.
  const MARKERS = {
    merge: {label: 'Summary blocks', fix: () => ({way: -1, to: {merge_percent: 1}}), panel: 'merge', side: 'down', pos: (S) => S.fixed + S.merge, tag: (S) => `Summaries ${pct(S.merge)}`,
      drag: (p, S) => setAgent('merge_percent', clamp(Math.round(p - S.fixed), 1, shareMax('merge'))),
      nudge: (d) => setAgent('merge_percent', clamp(agent('merge_percent') + d, 1, shareMax('merge')))},
    tail: {label: 'Verbatim tail', fix: () => ({way: 1, to: {tail_percent: 1}}), panel: 'conversation', side: 'up', flip: true, pos: (S) => S.trigger - S.tail, tag: (S) => `Tail ${pct(S.tail)}`,
      drag: (p, S) => setAgent('tail_percent', clamp(Math.round(S.trigger - p), 1, shareMax('tail'))),
      nudge: (d) => setAgent('tail_percent', clamp(agent('tail_percent') + d, 1, shareMax('tail')))},
    trigger: {label: 'Summary trigger', fix: () => ({way: 1, to: {trigger_percent: Math.max(agent('trigger_percent'), Math.floor(shares().fold))}}), panel: 'conversation', side: 'up', pos: (S) => S.trigger, tag: (S) => `Trigger ${pct(S.trigger)}`,
      drag: (p, S) => setAgent('trigger_percent', clamp(Math.round(p), triggerMin(), Math.max(10, Math.floor(S.fold)))),
      nudge: (d) => setAgent('trigger_percent', clamp(agent('trigger_percent') + d, triggerMin(), Math.max(10, Math.floor(shares().fold))))},
    output: {label: 'Output reservation', fix: () => ({way: -1, to: {output_tokens: 1024}}), panel: 'output', side: 'up', pos: (S) => S.trigger + S.out, tag: (S) => `Output ${short(S.O)}`,
      drag: (p, S) => setAgent('output_tokens', clamp(round((p - S.trigger) / 100 * S.C), 1024, outputMax())),
      nudge: (d) => setAgent('output_tokens', clamp(outputAll() + d * 1000, 1024, outputMax()))},
  };
  // The bar's regions, left to right: class, name, the settings panel it opens (none for the
  // margin), a one-line tooltip, and its extent in percent of the ceiling.
  const REGIONS = [
    {key: 'fixed', cls: 'is-fixed', label: 'Instructions, skills and tools', panel: 'fixed',
      tip: 'Instructions, skills and tool definitions sent on every call; compaction never folds them.',
      at: (S) => [0, S.fixed]},
    {key: 'summary', cls: 'is-summary', label: 'Summary blocks', panel: 'merge',
      tip: 'Summaries of folded history; past the merge threshold the oldest merge into one.',
      at: (S) => [S.fixed, S.fixed + S.merge]},
    {key: 'hist', cls: 'is-hist', label: 'Older history', panel: 'conversation',
      tip: 'Older conversation that the next summary folds away.',
      at: (S) => [S.fixed + S.merge, S.trigger - S.tail]},
    {key: 'tail', cls: 'is-tail', label: 'Verbatim tail', panel: 'conversation',
      tip: 'Recent conversation that every fold keeps word for word.',
      at: (S) => [Math.max(S.fixed + S.merge, S.trigger - S.tail), S.trigger]},
    {key: 'output', cls: 'is-output', label: 'Output reservation', panel: 'output',
      tip: 'Room kept on every call for the model’s reply.',
      at: (S) => [S.trigger, S.trigger + S.out]},
    {key: 'margin', cls: 'is-margin', label: 'Safety margin', panel: null,
      tip: `A fixed safety margin of ${100 - FOLD_PERCENT}% of the room for input, in case the token estimate runs low; it can’t be changed.`,
      at: (S) => [S.trigger + S.out, S.trigger + S.out + S.margin]},
    {key: 'room', cls: 'is-room', label: 'Room to grow', panel: 'ceiling',
      tip: 'Room the conversation can still grow into while the background summary is written; the run stops to fold when it runs out.',
      at: (S) => [S.trigger + S.out + S.margin, 100]},
  ];

  // ---- Frame ----
  const stage = h('div', 'mcs-stage'), bar = h('div', 'mcs-bar'); stage.append(bar);
  const ceilBtn = h('button', 'mcs-chip mcs-ceil'); ceilBtn.type = 'button';
  ceilBtn.addEventListener('click', (event) => { requestTouchVibration(event); select(selected === 'ceiling' ? null : 'ceiling'); });
  const warn = h('ul', 'mcs-warn');
  const panelHost = h('div');
  const status = h('p', 'ac-hint'); status.setAttribute('role', 'status'); status.style.margin = '6px 0 0';
  el.append(stage, warn, panelHost, status);

  const markerEls = {};
  for (const [key, def] of Object.entries(MARKERS)) {
    const mk = h('div', `mcs-mk mcs-mk-${key}`);
    mk.dataset.key = key; mk.setAttribute('role', 'slider'); mk.tabIndex = 0;
    if (disabled) mk.style.cursor = 'pointer';
    mk.append(h('span', 'mcs-line'), h('span', 'mcs-knob'));
    const tag = h('span', 'mcs-tag'); mk.append(tag); mk._tag = tag;
    const hint = h('span', 'mcs-hint'); hint.append(h('i')); hint.hidden = true; mk.append(hint); mk._hint = hint;
    let drag = null;
    mk.addEventListener('pointerdown', (e) => {
      if (e.button !== 0) return;
      e.preventDefault(); mk.focus({preventScroll: true});
      if (!disabled) mk.setPointerCapture(e.pointerId);
      drag = {x0: e.clientX, moved: false, was: selected};
    });
    mk.addEventListener('pointermove', (e) => {
      if (!drag || disabled) return;
      if (!drag.moved && Math.abs(e.clientX - drag.x0) < 3) return;
      if (!drag.moved) { drag.moved = true; dragging = true; if (selected !== def.panel) select(def.panel); }
      const r = bar.getBoundingClientRect();
      def.drag(clamp((e.clientX - r.left) / r.width, 0, 1) * 100, shares());
    });
    const end = () => {
      if (!drag) return;
      if (!drag.moved) select(drag.was === def.panel ? null : def.panel);
      else { dragging = false; flush(); }
      drag = null;
    };
    mk.addEventListener('pointerup', end); mk.addEventListener('pointercancel', end);
    mk.addEventListener('keydown', (e) => {
      const step = (e.shiftKey ? 5 : 1) * (def.flip ? -1 : 1);
      if (!disabled && (e.key === 'ArrowRight' || e.key === 'ArrowUp')) { e.preventDefault(); def.nudge(step); }
      else if (!disabled && (e.key === 'ArrowLeft' || e.key === 'ArrowDown')) { e.preventDefault(); def.nudge(-step); }
      else if (e.key === 'Enter' || e.key === ' ') { e.preventDefault(); select(selected === def.panel ? null : def.panel); }
      else if (e.key === 'Escape') select(null);
    });
    stage.append(mk);
    markerEls[key] = mk;
  }
  stage.append(ceilBtn);
  const segEls = {};
  for (const r of REGIONS) {
    const seg = h('div', `mcs-seg ${r.cls}`);
    seg.setAttribute('aria-label', r.label);
    tipAnchor(seg, () => r.tip);
    // tipAnchor opens the tooltip; a region with settings opens them as well.
    seg.addEventListener('click', (event) => { if (r.panel) { requestTouchVibration(event); select(selected === r.panel ? null : r.panel); } });
    seg.addEventListener('keydown', (e) => { if ((e.key === 'Enter' || e.key === ' ') && r.panel) select(selected === r.panel ? null : r.panel); });
    bar.append(seg); segEls[r.key] = seg;
  }

  /** Sets each label's `left` and `lane` and returns the number of lines. They share one, as near their
   *  markers (`x`) as the others let them, in the markers' order; only a bar too short to hold them side
   *  by side stacks them. */
  function lineUp(list, W) {
    const GAP = 6, groups = [];
    const at = (g) => clamp(g.sum / g.list.length, 0, Math.max(0, W - g.w));
    for (const t of list) {
      let g = {list: [t], w: t.w, sum: clamp(t.x - t.w / 2, 0, Math.max(0, W - t.w))};
      for (let last = groups.at(-1); last && at(last) + last.w + GAP > at(g); last = groups.at(-1)) {
        groups.pop();
        g = {list: [...last.list, ...g.list], w: last.w + GAP + g.w, sum: last.sum + g.sum - g.list.length * (last.w + GAP)};
      }
      groups.push(g);
    }
    for (const g of groups) { let left = at(g); for (const t of g.list) { t.left = left; t.lane = 0; left += t.w + GAP; } }
    if (list.reduce((sum, t) => sum + t.w, (list.length - 1) * GAP) <= W + 1) return 1;
    const lanes = [];
    for (const t of list) {
      t.left = clamp(t.x - t.w / 2, 0, Math.max(0, W - t.w));
      t.lane = lanes.findIndex((e) => t.left > e + GAP);
      if (t.lane < 0) t.lane = lanes.push(0) - 1;
      lanes[t.lane] = t.left + t.w;
    }
    return Math.max(1, lanes.length);
  }
  function placeMarkers(S) {
    const W = stage.clientWidth, placed = [], way = fixes();
    for (const [key, def] of Object.entries(MARKERS)) {
      markerEls[key].hidden = !!def.hide?.();
      if (markerEls[key].hidden) continue;
      const mk = markerEls[key], p = clamp(def.pos(S), 0, 100), x = p / 100 * W;
      mk.style.left = x + 'px';
      mk._tag.textContent = def.tag(S);
      mk.classList.toggle('is-active', selected === def.panel);
      mk.setAttribute('aria-label', def.label);
      mk.setAttribute('aria-valuetext', `${def.label} ${def.tag(S).replace(/^\S+ /, '')} of the ceiling${way[key] ? `. Move it ${way[key] < 0 ? 'left' : 'right'} to fix the problem below` : ''}`);
      mk.setAttribute('aria-valuenow', String(Math.round(p))); mk.setAttribute('aria-valuemin', '0'); mk.setAttribute('aria-valuemax', '100');
      placed.push({def, mk, x, way: way[key] || 0});
    }
    // The labels above the bar share a line, and so do those below it, the ceiling's at the bar's end.
    placed.sort((a, b) => a.x - b.x);
    // The arrows reach from their knob toward the next one, and share the room with one that points back.
    placed.forEach((q, i) => {
      const hint = q.mk._hint, next = placed[i + q.way];
      hint.hidden = !q.way;
      if (!q.way) return;
      const room = Math.abs((next ? next.x : q.way < 0 ? 0 : W) - q.x) - (next ? 2 * KNOB : KNOB);
      hint.classList.toggle('is-left', q.way < 0);
      hint.style.width = clamp(next?.way === -q.way ? room / 2 : room, 14, 44) + 'px';
    });
    const tags = placed.map((q) => ({q, x: q.x, w: q.mk._tag.offsetWidth})), end = {x: W, w: ceilBtn.offsetWidth};
    const up = lineUp(tags.filter((t) => t.q.def.side === 'up'), W), down = lineUp([...tags.filter((t) => t.q.def.side === 'down'), end], W);
    for (const t of tags) { t.q.lane = t.lane; t.q.tagLeft = t.left - t.x + 11; }
    const top = up * LANE + 6;
    stage.style.paddingTop = top + 'px';
    stage.style.paddingBottom = (down * LANE + 6) + 'px';
    ceilBtn.style.left = end.left + 'px'; ceilBtn.style.top = (top + BAR_H + 4 + end.lane * LANE) + 'px';
    for (const q of placed) {
      q.mk.style.top = (top - 6) + 'px'; q.mk.style.height = (BAR_H + 12) + 'px';
      q.mk._tag.style.left = q.tagLeft + 'px';
      const off = 14 + q.lane * LANE;
      if (q.def.side === 'up') { q.mk._tag.style.bottom = (BAR_H + off - 4) + 'px'; q.mk._tag.style.top = ''; }
      else { q.mk._tag.style.top = (BAR_H + off - 4) + 'px'; q.mk._tag.style.bottom = ''; }
    }
  }

  function render() {
    const S = shares();
    for (const r of REGIONS) {
      const [from, to] = r.at(S), size = Math.max(0, to - from), seg = segEls[r.key];
      seg.hidden = !(size > 0);
      seg.style.width = size + '%';
      seg.setAttribute('aria-label', `${r.label}: ${pct(size)} of the ceiling, ${fmt(size / 100 * S.C)} tokens`);
      seg.classList.toggle('is-dim', !!selected && selected !== r.panel);
    }
    placeMarkers(S);
    ceilBtn.textContent = `Ceiling ${fmt(S.C)}`; ceilBtn.setAttribute('aria-pressed', String(selected === 'ceiling'));
    paintWarnings();
    panel?.sync();
    onExceptions?.();
  }
  // One note per model that doesn't fit: what is wrong, and Resolve where moving something can fix it.
  let painted = '';
  function paintWarnings() {
    const notes = models().map((id) => ({id, lines: problems(id)})).filter((n) => n.lines.length)
      .map((n) => { const p = disabled ? null : plan(n.id); return {...n, name: name(n.id), fix: p && planText(p)}; });
    if (same(notes, painted)) return;     // a press on Resolve is not cut off by a repaint
    painted = notes;
    warn.replaceChildren(...notes.map((n) => {
      const li = h('li');
      for (const line of n.lines) li.append(h('p', null, `${n.name}: ${line[0].toLowerCase()}${line.slice(1)}`));
      if (n.fix) {
        const row = h('div', 'mcs-fix'), button = h('button', 'btn btn-sm btn-primary', 'Resolve');
        button.type = 'button'; button.setAttribute('aria-label', `Resolve for ${n.name}`);
        button.addEventListener('click', (event) => { requestTouchVibration(event); resolve(n.id); });
        row.append(button, h('span', null, n.fix)); li.append(row);
      }
      return li;
    }));
  }
  /** How the agent's settings work out differently on this model, one sentence each; [] when they don't. */
  function exceptions(id) {
    if (!models().includes(id)) return [];
    const L = limits(id), out = [];
    if (L.inputHeld) out.push(`It accepts requests of at most ${fmt(L.input)} tokens, so when it runs the ceiling drops to ${fmt(L.ceiling)} (that plus the output reservation) and every share is taken of that.`);
    else if (L.ceilingReduced) out.push(`Its limit is ${fmt(L.window)} tokens, so when it runs the ceiling drops to ${fmt(L.ceiling)} and every share is taken of that.`);
    if (L.triggerLowered) out.push(`${agent('trigger_percent')}% of its ceiling (${fmt(L.triggerShare)}) is past its fold point, so its summary starts at ${fmt(L.fold)}.`);
    if (L.outputReduced) out.push(`It writes at most ${fmt(L.output)} tokens, so its output reservation is ${fmt(L.output)}.`);
    return out;
  }

  // ---- Fields ----
  const limitNote = (k) => ` It can go up to ${shareMax(k)}% here, so that it fits under the summary trigger with the instructions, the ${k === 'tail' ? 'summary blocks' : 'verbatim tail'} and a minimum fold.`;
  function fieldTop(label, scope = 'All models') {
    const top = h('div', 'mcs-f-top');
    top.append(h('span', 'mcs-f-label', label), h('span', 'mcs-scope', scope));
    return top;
  }
  const niceRound = (v) => v >= 100000 ? round(v, 5000) : v >= 10000 ? round(v, 1000) : v >= 1000 ? round(v, 100) : Math.round(v);
  function numberField(spec) {
    const f = h('div', 'mcs-f'), top = fieldTop(spec.label, spec.scope);
    const ctl = h('div', 'mcs-f-ctl');
    const range = h('input'); range.type = 'range'; range.min = '0'; range.max = '1000'; range.step = '1'; range.setAttribute('aria-label', spec.label);
    const lo = spec.sliderMin ?? spec.min, hi = () => Math.max(lo + 1, (typeof spec.sliderMax === 'function' ? spec.sliderMax() : spec.sliderMax) ?? spec.max);
    const toSlider = (v) => { const H = hi(); return spec.log ? Math.log(Math.max(v, lo) / lo) / Math.log(H / lo) * 1000 : (v - lo) / (H - lo) * 1000; };
    const fromSlider = (s) => { const H = hi(); return spec.log ? niceRound(lo * Math.pow(H / lo, s / 1000)) : Math.round(lo + (H - lo) * s / 1000); };
    const least = () => spec.minNow?.() ?? spec.min;
    const box = h('label', 'mcs-num'), input = h('input'); input.inputMode = 'numeric'; input.setAttribute('aria-label', spec.label + ' value');
    box.append(input, h('span', null, spec.unit));
    ctl.append(range, box);
    const err = h('p', 'mcs-f-err');
    f.append(top, ctl, err);
    const hintEl = spec.hint ? h('p', 'mcs-f-hint', typeof spec.hint === 'function' ? '' : spec.hint) : null;
    if (hintEl) f.append(hintEl);
    range.disabled = input.disabled = disabled;
    range.addEventListener('input', () => { err.textContent = ''; spec.set(clamp(fromSlider(Number(range.value)), least(), typeof spec.maxNow === 'function' ? spec.maxNow() : spec.max)); });
    range.addEventListener('change', flush);
    input.addEventListener('change', () => {
      const n = Number(input.value.replace(/[,\s%]/g, '')), max = typeof spec.maxNow === 'function' ? spec.maxNow() : spec.max;
      if (!Number.isSafeInteger(n) || n < least() || n > max) { err.textContent = `Enter a whole number from ${fmt(least())} to ${fmt(max)}.`; sync(); return; }
      err.textContent = ''; spec.set(n); flush();
    });
    function sync() {
      const v = spec.get();
      if (document.activeElement !== range) range.value = String(clamp(toSlider(v), 0, 1000));
      if (document.activeElement !== input) input.value = fmt(v);
      if (hintEl && typeof spec.hint === 'function') hintEl.textContent = spec.hint();
      f.classList.toggle('is-drafted', spec.drafted());
    }
    return {el: f, sync};
  }
  // A share of the ceiling (slider and percent) with a token fallback beside it, used when the
  // share comes to less: {label, pctKey, tokensKey, pctMin, pctMax(), fallbackLabel, hint()}.
  function shareField(spec) {
    const f = h('div', 'mcs-f'), top = fieldTop(spec.label);
    const ctl = h('div', 'mcs-f-ctl');
    const range = h('input'); range.type = 'range'; range.min = String(spec.pctMin); range.step = '1';
    range.setAttribute('aria-label', spec.label + ' share of the ceiling');
    const box = h('label', 'mcs-num mcs-num-sm'), input = h('input'); input.inputMode = 'numeric'; input.setAttribute('aria-label', spec.label + ' percent');
    box.append(input, h('span', null, '%'));
    ctl.append(range, box);
    const fb = h('div', 'mcs-f-fallback'), fbBox = h('label', 'mcs-num'), fbInput = h('input');
    fbInput.inputMode = 'numeric'; fbInput.setAttribute('aria-label', spec.label + ' ' + spec.fallbackLabel);
    fbBox.append(fbInput, h('span', null, 'tokens'));
    fb.append(h('span', 'mcs-f-sublabel', spec.fallbackLabel), fbBox);
    const err = h('p', 'mcs-f-err'), hint = h('p', 'mcs-f-hint');
    f.append(top, ctl, fb, err, hint);
    range.disabled = input.disabled = fbInput.disabled = disabled;
    range.addEventListener('input', () => { err.textContent = ''; setAgent(spec.pctKey, Math.min(Number(range.value), spec.pctMax())); });
    range.addEventListener('change', flush);
    input.addEventListener('change', () => {
      const n = Number(input.value.replace(/[\s%]/g, '')), max = spec.pctMax();
      if (!Number.isSafeInteger(n) || n < spec.pctMin || n > max) { err.textContent = `Enter a whole number from ${spec.pctMin} to ${max}.`; sync(); return; }
      err.textContent = ''; setAgent(spec.pctKey, n); flush();
    });
    fbInput.addEventListener('change', () => {
      const n = Number(fbInput.value.replace(/[,\s]/g, ''));
      if (!Number.isSafeInteger(n) || n < 1 || n > 1000000) { err.textContent = 'Enter a whole number of tokens from 1 to 1,000,000.'; sync(); return; }
      err.textContent = ''; setAgent(spec.tokensKey, n); flush();
    });
    function sync() {
      range.max = String(Math.max(spec.pctMax(), agent(spec.pctKey)));   // a share already past the limit still shows
      if (document.activeElement !== range) range.value = String(agent(spec.pctKey));
      if (document.activeElement !== input) input.value = String(agent(spec.pctKey));
      if (document.activeElement !== fbInput) fbInput.value = fmt(agent(spec.tokensKey));
      hint.textContent = spec.hint();
      f.classList.toggle('is-drafted', !same(local[spec.pctKey], publishedC()[spec.pctKey]) || !same(local[spec.tokensKey], publishedC()[spec.tokensKey]));
    }
    return {el: f, sync};
  }
  // A target on a slider whose top is a maximum set in its own field: {label, targetKey, maxKey,
  // min, maxLimit, maxLabel, hint()}. A target above the maximum, or a maximum below the target,
  // is refused with an error.
  function targetField(spec) {
    const f = h('div', 'mcs-f'), top = fieldTop(spec.label);
    const ctl = h('div', 'mcs-f-ctl');
    const range = h('input'); range.type = 'range'; range.min = String(spec.min); range.step = '256';
    range.setAttribute('aria-label', spec.label + ' target');
    const box = h('label', 'mcs-num'), input = h('input'); input.inputMode = 'numeric'; input.setAttribute('aria-label', spec.label + ' target value');
    box.append(input, h('span', null, 'tokens'));
    ctl.append(range, box);
    const mx = h('div', 'mcs-f-fallback'), mxBox = h('label', 'mcs-num'), mxInput = h('input');
    mxInput.inputMode = 'numeric'; mxInput.setAttribute('aria-label', spec.label + ' ' + spec.maxLabel.toLowerCase());
    mxBox.append(mxInput, h('span', null, 'tokens'));
    mx.append(h('span', 'mcs-f-sublabel', spec.maxLabel), mxBox);
    const err = h('p', 'mcs-f-err'), hint = h('p', 'mcs-f-hint');
    f.append(top, ctl, mx, err, hint);
    range.disabled = input.disabled = mxInput.disabled = disabled;
    range.addEventListener('input', () => { err.textContent = ''; setAgent(spec.targetKey, clamp(Number(range.value), spec.min, agent(spec.maxKey))); });
    range.addEventListener('change', flush);
    input.addEventListener('change', () => {
      const n = Number(input.value.replace(/[,\s]/g, '')), max = agent(spec.maxKey);
      if (!Number.isSafeInteger(n) || n < spec.min) { err.textContent = `Enter a whole number of tokens from ${fmt(spec.min)} to ${fmt(max)}.`; sync(); return; }
      if (n > max) { err.textContent = `The target can’t be above the ${spec.maxLabel.toLowerCase()} of ${fmt(max)} tokens.`; sync(); return; }
      err.textContent = ''; setAgent(spec.targetKey, n); flush();
    });
    mxInput.addEventListener('change', () => {
      const n = Number(mxInput.value.replace(/[,\s]/g, '')), target = agent(spec.targetKey);
      if (!Number.isSafeInteger(n) || n < spec.min || n > spec.maxLimit) { err.textContent = `Enter a whole number of tokens from ${fmt(spec.min)} to ${fmt(spec.maxLimit)}.`; sync(); return; }
      if (n < target) { err.textContent = `The ${spec.maxLabel.toLowerCase()} can’t be below the target of ${fmt(target)} tokens. Lower the target first.`; sync(); return; }
      err.textContent = ''; setAgent(spec.maxKey, n); flush();
    });
    function sync() {
      range.max = String(agent(spec.maxKey));
      if (document.activeElement !== range) range.value = String(agent(spec.targetKey));
      if (document.activeElement !== input) input.value = fmt(agent(spec.targetKey));
      if (document.activeElement !== mxInput) mxInput.value = fmt(agent(spec.maxKey));
      hint.textContent = spec.hint();
      f.classList.toggle('is-drafted', !same(local[spec.targetKey], publishedC()[spec.targetKey]) || !same(local[spec.maxKey], publishedC()[spec.maxKey]));
    }
    return {el: f, sync};
  }
  function toggleField(spec) {
    const f = h('div', 'mcs-f'), row = h('div', 'mcs-f-row'), left = h('div');
    left.append(fieldTop(spec.label)); if (spec.hint) left.append(h('p', 'mcs-f-hint', spec.hint));
    // The app's shared switch, as on every other settings row.
    const toggle = createSwitch({label: spec.label, disabled, onChange: (on) => { spec.set(on); flush(); }});
    row.append(left, toggle.element); f.append(row);
    return {el: f, sync() { toggle.setValue(spec.get()); f.classList.toggle('is-drafted', spec.drafted()); }};
  }
  const agentNum = (key, label, hint, unit, min, max, extra = {}) => numberField({label, hint, unit, min, max,
    get: () => agent(key), set: (v) => setAgent(key, v), drafted: () => !same(local[key], publishedC()[key]), ...extra});
  // One line per model: what a share comes to on it.
  const perModel = (fn) => models().map((id) => { const L = limits(id); return L ? `${esc(name(id))} <b>${fn(L)}</b>` : null; }).filter(Boolean).join(' · ');
  const publishedKeep = () => ({...KEEP_DEFAULT, ...(publishedC().keep_alive || {})});

  // Keep-alive: one switch, and what it depends on while it is on.
  function keepFields() {
    const field = (key, label, hint) => toggleField({label, hint, get: () => keep()[key], set: (v) => setKeep(key, v), drafted: () => !same(keep()[key], publishedKeep()[key])});
    const whileOn = (f) => { f.el.classList.add('is-sub'); return {el: f.el, sync() { f.el.hidden = !keep().enabled; f.sync(); }}; };
    return [
      field('enabled', 'Keep-alive (experimental)', 'Shortly before a model’s cache timeout, resends the last request with a one-word question so the provider keeps its prompt cache warm. Each ping is a small extra model call.'),
      ...[numberField({label: 'Stop after', unit: 'min', min: 1, max: 240, hint: 'Stop pinging this long after the session’s last real model call.',
        get: () => keep().limit_minutes, set: (v) => setKeep('limit_minutes', v), drafted: () => !same(keep().limit_minutes, publishedKeep().limit_minutes)}),
      field('completed', 'While completed', 'The last run finished normally.'),
      field('needs_input', 'While waiting for you', 'The agent asked for input or an approval.'),
      field('stopped', 'While stopped', 'The run was stopped.'),
      field('error', 'After an error', 'The run failed or paused on an error.')].map(whileOn),
    ];
  }

  const PANELS = {
    fixed: {title: 'Instructions, skills and tools', color: 'var(--mcs-fixed)',
      hint: 'Sent on every call ahead of the history (estimated). Compaction never folds them; trim them on Abilities.',
      readout: (S) => {
        const need = (l) => fixed() + l.tail + agent('summary_tokens') + reserve() + l.output;
        return [`<b>${fmt(fixed())}</b> tokens, <b>${pct(S.fixed)}</b> of the ceiling. With the verbatim tail, summary allowance, summary reserve and output reservation each model needs:`,
          perModel((l) => `${fmt(need(l))} of ${fmt(l.ceiling)}` + (need(l) > l.ceiling ? ' (does not fit)' : ''))];
      },
      fields: () => []},
    merge: {title: 'Summary blocks', color: 'var(--mcs-summary)',
      hint: 'Each fold adds a summary block. Past the merge threshold the oldest blocks merge into one, keeping the newest two.',
      readout: (S) => [`Summary blocks merge past <b>${pct(S.merge)}</b> of the ceiling, or ${fmt(agent('merge_floor_tokens'))} tokens if that comes to less:`,
        perModel((L) => fmt(L.merge) + (L.mergeRaw < agent('merge_floor_tokens') ? ' (minimum)' : ''))],
      fields: () => [
        shareField({label: 'Total summary allowance', pctKey: 'merge_percent', tokensKey: 'merge_floor_tokens', pctMin: 1, pctMax: () => shareMax('merge'), fallbackLabel: 'Fallback',
          hint: () => `Summary blocks add up to ${agent('merge_percent')}% of the ceiling. On smaller ceilings, the summary blocks add up to ${fmt(agent('merge_floor_tokens'))} tokens. At this point, older blocks get merged and the latest 2 blocks remain unchanged.${limitNote('merge')}`}),
        targetField({label: 'Individual summary block', targetKey: 'summary_tokens', maxKey: 'max_summary_tokens', min: 512, maxLimit: 20000, maxLabel: 'Maximum',
          hint: () => `Each summary targets ${fmt(agent('summary_tokens'))} tokens. Summaries over ${fmt(agent('max_summary_tokens'))} tokens get rejected and retried.`}),
      ]},
    conversation: {title: 'Conversation history', color: 'var(--mcs-bg)',
      hint: 'When older conversation is summarized while the agent keeps working, and how much stays word for word.',
      readout: (S) => [`The summary starts at <b>${pct(S.trigger)}</b> of the ceiling; the run stops to fold at <b>${pct(S.fold)}</b>:`,
        perModel((L) => fmt(L.trigger) + (L.ownTrigger ? ' (own)' : L.triggerLowered ? ' (fold point)' : '')),
        `Each fold keeps <b>${pct(S.tail)}</b> word for word:`,
        perModel((L) => fmt(L.tail) + (L.tailRaw < agent('tail_floor_tokens') ? ' (fallback)' : ''))],
      fields: () => [
        agentNum('trigger_percent', 'Summary trigger', 'Share of each model’s ceiling at which a background summary starts. On a smaller model, where that lands past its fold point (its limit minus the output reservation and the 2% margin), the summary starts at the fold point instead. A model’s own trigger in its row overrides it.', '%', 10, 95,
          {minNow: triggerMin, maxNow: () => Math.max(10, Math.floor(shares().fold))}),
        agentNum('min_fold_tokens', 'Minimum fold', 'Smallest history a manual /compact or task fold will summarize, in tokens. Less than this and the fold is refused. The same room is kept free under the summary trigger, so every summary has enough to fold.', 'tokens', 1, 10000000, {sliderMin: 1000, sliderMax: 100000, log: true}),
        shareField({label: 'Verbatim tail', pctKey: 'tail_percent', tokensKey: 'tail_floor_tokens', pctMin: 1, pctMax: () => shareMax('tail'), fallbackLabel: 'Fallback',
          hint: () => `Each fold keeps the latest ${agent('tail_percent')}% of the ceiling word for word. On smaller ceilings, it keeps the latest ${fmt(agent('tail_floor_tokens'))} tokens. Everything older is summarized, cut at a whole turn.${limitNote('tail')}`}),
        toggleField({label: 'Fold when the cache is lost', hint: 'After a resume past the cache timeout, a model change, or a fork or undo, the Compaction model summarizes everything before the verbatim tail. Off: only above the trigger.',
          get: () => local.fold_when_cache_lost !== false, set: (v) => setAgent('fold_when_cache_lost', v ? undefined : false),
          drafted: () => (local.fold_when_cache_lost !== false) !== (publishedC().fold_when_cache_lost !== false)}),
        ...keepFields(),
      ]},
    output: {title: 'Output reservation', color: 'var(--mcs-out)',
      hint: 'Room kept for the reply inside the ceiling, for every model; each call asks the provider for at most this much.',
      readout: (S) => [`<b>${fmt(S.O)}</b> tokens (${pct(S.out)} of the ceiling) are kept for the reply. A model with a lower maximum output keeps its maximum:`,
        perModel((L) => fmt(L.output) + (L.outputReduced ? ' (model max)' : ''))],
      fields: () => [
        agentNum('output_tokens', 'Output reservation', 'Tokens kept for the reply on every model, held at a model’s maximum output when that is lower.', 'tokens', 1024, 1000000,
          {sliderMin: 1024, sliderMax: () => Math.max(2048, ceilingAll() - 16384), log: true, maxNow: () => Math.max(1024, ceilingAll() - 16384)}),
      ]},
    ceiling: {title: 'Token ceiling', color: 'var(--fg-1)',
      hint: 'The most one call may hold, request and reply together, for every model. The bar ends here.',
      readout: (S) => [`Ceiling <b>${fmt(S.C)}</b> tokens. A model whose own limit is lower runs with its limit:`,
        perModel((L) => fmt(L.ceiling) + (L.ceilingReduced ? ' (model limit)' : ''))],
      fields: () => [
        agentNum('ceiling_tokens', 'Token ceiling', 'The most one call may hold on any model of this agent. A model with a lower limit uses its limit.', 'tokens', 32768, 10000000,
          {sliderMin: 50000, sliderMax: () => Math.max(2000000, ...models().map((id) => info(id).context_tokens || 0)), log: true}),
      ]},
  };

  let panel = null;
  function openPanel() {
    panelHost.replaceChildren(); panel = null;
    if (!selected) return;
    const P = PANELS[selected];
    const box = h('div', 'mcs-panel'); box.setAttribute('role', 'region'); box.setAttribute('aria-label', P.title + ' settings');
    const ph = h('div', 'mcs-panel-head'), txt = h('div'), t = h('h4'), sw = h('i'); sw.style.background = P.color;
    t.append(sw, document.createTextNode(P.title)); txt.append(t, h('p', null, P.hint));
    const x = h('button', 'mcs-x', '×'); x.type = 'button'; x.setAttribute('aria-label', 'Close'); x.addEventListener('click', (event) => { requestTouchVibration(event); select(null); });
    ph.append(txt, x); box.append(ph);
    const ro = h('div', 'mcs-readout'); box.append(ro);
    const fields = h('div', 'mcs-fields'), list = [];
    for (const spec of P.fields()) { fields.append(spec.el); list.push(spec); }
    if (list.length) box.append(fields);
    panelHost.append(box);
    panel = {sync() {
      const lines = P.readout(shares());
      ro.hidden = !lines.length; ro.innerHTML = lines.join('<br>');
      for (const f of list) f.sync();
    }};
    panel.sync();
  }
  function select(key) { selected = key; openPanel(); render(); }

  el.addEventListener('keydown', (e) => { if (e.key === 'Escape' && selected && !e.target.closest?.('.mcs-mk')) select(null); });
  new ResizeObserver(() => placeMarkers(shares())).observe(stage);

  function refresh() { clearTimeout(timer); timer = null; pull(); openPanel(); render(); }
  // Every draft change (rows included, since the per-model lines read them): follow it unless
  // an edit here is still on its way.
  function tint() { if (busy()) return; pull(); render(); }
  refresh();
  return {refresh, tint, flush, select, exceptions, problems};
}
