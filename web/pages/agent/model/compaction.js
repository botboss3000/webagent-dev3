'use strict';
// Context compaction on the agent Model page: the agent-wide card and each model row's own
// limits. Everything here edits the shared model draft; the server's draft view
// (GET /models/agents/{id}/model-draft) supplies the app defaults, each text model's window
// and its default limits.
import {_markDrafted} from '../../../components/models/dom-utils.js';
import {createConfigList, createNumberRow, createSelectRow, createToggleRow} from '../../../components/config-rows/config-rows.js';
import {createConfigText} from '../../../components/config-text/config-text.js';

const MAX_TOKENS = 1000000;
const MAX_CEILING = 10000000;
// The runtime's bound for the merge cap, minimum fold and tail floor (MAX_THRESHOLD_TOKENS).
const MAX_THRESHOLD_TOKENS = 10000000;
const MAX_CACHE_MINUTES = 1440;
const MAX_TASKS_RETAINED = 9;
const tokens = (n) => Number(n).toLocaleString();

/** The card's card-head look, shared with the model table's own cards. */
function card(title, hint) {
  const el = document.createElement('section');
  el.className = 'card mt-card model-compaction-card';
  const head = document.createElement('div'); head.className = 'card-head';
  const text = document.createElement('div'); text.className = 'mt-card-text';
  const h = document.createElement('h3'); h.className = 'card-title'; h.textContent = title;
  const p = document.createElement('p'); p.className = 'card-hint'; p.textContent = hint;
  text.append(h, p); head.append(text); el.append(head);
  return el;
}

// Agent-wide number settings: key, title, hint, min, max.
const FIELDS = [
  ['trigger_percent', 'Summary trigger', 'Share of each model’s room for input (its ceiling less the output reservation), in percent, at which a background summary starts while the agent keeps working. Applies to models whose own Summary trigger is blank. The run stops to fold at 98%, so a higher share means fewer summaries but less time for one to finish before a pause.', 10, 95],
  ['tail_percent', 'Verbatim tail', 'Share of each model’s ceiling, in percent, kept word for word after every fold, held between the floor and the cap below. A fold rounds it up to whole turns.', 1, 90],
  ['tail_floor_tokens', 'Verbatim tail floor', 'Least recent history, in tokens, every fold keeps word for word.', 1, MAX_THRESHOLD_TOKENS],
  ['tail_tokens', 'Verbatim tail cap', 'Most recent history, in tokens, the verbatim tail reserves.', 1, MAX_TOKENS],
  ['summary_tokens', 'Summary allowance', 'Tokens a summary block may use. A larger allowance keeps more detail when a block covers a long stretch of history.', 1, MAX_TOKENS],
  ['max_summary_tokens', 'Summary block limit', 'Largest summary block stored in the conversation, in tokens.', 1, 16384],
  ['merge_percent', 'Merge threshold', 'Share of each model’s ceiling, in percent, that the summary blocks together may reach. Past it the oldest are merged into one block, keeping the newest two. Held at or below the cap below.', 1, 90],
  ['merge_tokens', 'Merge threshold cap', 'Most summary blocks, in tokens, kept before the oldest are merged.', 1, MAX_THRESHOLD_TOKENS],
  ['min_fold_tokens', 'Minimum fold', 'Smallest history a manual /compact or task fold will summarize, in tokens. Less than this and the fold is refused.', 1, MAX_THRESHOLD_TOKENS],
  ['max_source_tokens', 'Summary input limit', 'Largest history one fold may cover, in tokens. Raise it to summarize everything up to the verbatim tail instead of only the oldest exchange.', 1, 1048576],
  ['tool_result_preview_tokens', 'Tool result preview', 'Largest tool result kept word for word inside a summary input, in tokens.', 256, 16384],
];
/** Titles of the agent-wide settings, for the save shelf's change list. */
export const COMPACTION_TITLES = {...Object.fromEntries(FIELDS.map(([key, title]) => [key, title])),
  fold_tasks_retained: 'Fold boundary', fold_when_cache_lost: 'Fold when the cache is lost', keep_alive: 'Cache keep-alive'};
// Session states that keep the cache warm, with their defaults.
const KEEP_STATES = [
  ['completed', 'While completed', 'The last run finished normally.', true],
  ['needs_input', 'While waiting for you', 'The agent asked for input or an approval.', true],
  ['stopped', 'While stopped', 'The run was stopped.', false],
  ['error', 'After an error', 'The run failed or paused on an error.', false],
];

/** The agent-wide "Context compaction" card. `draft` is the adapter's draft actions. */
export function mountCompactionCard(host, draft, {canManage}) {
  const el = card('Context compaction', 'How every model on this agent folds older history into summaries. '
    + 'Each model’s own ceiling, output reservation, trigger and cache timeout are in its row under Models.');
  host.append(el);
  const fixed = document.createElement('p'); fixed.className = 'ac-hint model-compaction-fixed';
  el.append(fixed);
  const settings = () => structuredClone(draft.view()?.draft?.compaction || {});
  const defaults = () => draft.view()?.defaults || {};
  const value = (key) => settings()[key] ?? defaults()[key] ?? 0;
  const save = (change) => { const next = settings(); change(next); return draft.saveCompaction(next); };
  const disabled = !canManage;
  const list = createConfigList(el, {label: 'Context compaction'});
  const rows = new Map();
  const foldValue = () => settings().fold_tasks_retained == null ? 'verbatim' : String(settings().fold_tasks_retained);
  rows.set('fold_boundary', createSelectRow(list, {draft: true, title: 'Fold boundary', disabled,
    options: [['verbatim', 'Verbatim limit'], ['0', 'Tasks: current task'], ['1', 'Tasks: current + 1'],
      ['2', 'Tasks: current + 2'], ['3', 'Tasks: current + 3']],
    value: foldValue(),
    hint: 'Verbatim limit folds the oldest history once the request reaches the model’s trigger, keeping the verbatim tail. '
      + 'Tasks folds whole finished tasks from the session task list when a new task starts, keeping the ones chosen here. The trigger and ceiling still apply as a safety limit.',
    onSave: (next) => save((s) => { if (next === 'verbatim') delete s.fold_tasks_retained; else s.fold_tasks_retained = Number(next); })}));
  for (const [key, title, hint, min, max] of FIELDS) {
    rows.set(key, createNumberRow(list, {draft: true, title, hint, value: value(key), min, max, disabled,
      onSave: (next) => {
        if (!Number.isSafeInteger(next) || next < min || next > max) throw Error('Enter a whole number from ' + tokens(min) + ' to ' + tokens(max) + '.');
        return save((s) => { s[key] = next; });
      }}));
  }
  rows.set('fold_when_cache_lost', createToggleRow(list, {draft: true, title: 'Fold when the cache is lost', disabled,
    value: settings().fold_when_cache_lost !== false,
    hint: 'Before the first call after a resume past the model’s cache timeout, on a different model (a backup taking over or a mode change), '
      + 'or after a fork or undo the cache cannot carry over, '
      + 'the Compaction model summarizes everything before the verbatim tail. Off: those folds happen only above that model’s trigger.',
    onSave: (next) => save((s) => { s.fold_when_cache_lost = next; })}));
  // Keep-alive: one expandable row; its switch turns it on, the row opens its settings.
  const keepList = createConfigList(el, {label: 'Cache keep-alive (experimental)'});
  const keepItem = document.createElement('div'); keepItem.className = 'ac-row';
  keepList.append(keepItem);
  const keepOf = (c) => ({enabled: false, limit_minutes: 240, ...Object.fromEntries(KEEP_STATES.map(([k, , , on]) => [k, on])), ...(c.keep_alive || {})});
  const keep = () => keepOf(settings());
  const saveKeep = (change) => save((s) => { const next = keep(); change(next); s.keep_alive = next; });
  rows.set('keep_alive_enabled', createToggleRow(keepItem, {draft: true, title: 'Keep cache warm (experimental)', disabled, value: keep().enabled,
    hint: 'Shortly before the cache timeout, resend the session’s last request with a one-word question so the provider keeps it cached. '
      + 'Each ping is a small extra model call; its answer is not saved. Opening a session before its cache times out also earns it one ping.',
    onSave: (next) => saveKeep((k) => { k.enabled = next; })}));
  const keepHead = keepItem.querySelector('.ac-ability-row');
  const chevron = document.createElement('span');
  chevron.className = 'ac-row-chevron ac-row-chevron--left';
  chevron.innerHTML = '<svg viewBox="0 0 24 24" width="14" height="14" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><polyline points="9 18 15 12 9 6"/></svg>';
  keepHead.prepend(chevron);
  keepHead.tabIndex = 0;
  keepHead.setAttribute('role', 'button');
  keepHead.setAttribute('aria-expanded', 'false');
  const keepBody = document.createElement('div'); keepBody.className = 'ac-ability-body';
  keepItem.append(keepBody);
  const toggleKeep = () => keepHead.setAttribute('aria-expanded', String(keepItem.classList.toggle('expanded')));
  keepHead.addEventListener('click', (event) => { if (!event.target.closest('.conn-toggle-wrap, input, button')) toggleKeep(); });
  keepHead.addEventListener('keydown', (event) => {
    if (event.target === keepHead && (event.key === 'Enter' || event.key === ' ')) { event.preventDefault(); toggleKeep(); }
  });
  rows.set('keep_alive_limit_minutes', createNumberRow(keepBody, {draft: true, title: 'Stop after (minutes)', disabled, value: keep().limit_minutes, min: 1, max: 240,
    hint: 'Stop pinging this long after the session’s last real model call (at most 240).',
    onSave: (next) => {
      if (!Number.isSafeInteger(next) || next < 1 || next > 240) throw Error('Enter a whole number from 1 to 240.');
      return saveKeep((k) => { k.limit_minutes = next; });
    }}));
  for (const [key, title, hint] of KEEP_STATES) {
    rows.set('keep_alive_' + key, createToggleRow(keepBody, {draft: true, title, hint, disabled, value: keep()[key],
      onSave: (next) => saveKeep((k) => { k[key] = next; })}));
  }
  // Shows the current draft's values; called after Publish, Discard or another manager's draft.
  function refresh() {
    const view = draft.view();
    fixed.textContent = view ? 'Fixed context on every call (instructions, skills, tools; estimated): '
      + tokens(view.fixed_tokens || 0) + ' tokens. With the verbatim tail and the summary allowance it must fit every model.' : '';
    rows.get('fold_boundary').setValue(foldValue());
    for (const [key] of FIELDS) rows.get(key).setValue(value(key));
    rows.get('fold_when_cache_lost').setValue(settings().fold_when_cache_lost !== false);
    const k = keep();
    rows.get('keep_alive_enabled').setValue(k.enabled);
    rows.get('keep_alive_limit_minutes').setValue(k.limit_minutes);
    for (const [key] of KEEP_STATES) rows.get('keep_alive_' + key).setValue(k[key]);
  }
  // Tints each setting whose draft value differs from the published one; it clears on
  // Publish, Discard, an undo or a change back to the published value.
  function tint() {
    const published = draft.view()?.published?.compaction;
    if (!published) return;
    const now = settings(), live = keepOf(published), k = keep();
    const differs = (a, b) => JSON.stringify(a ?? null) !== JSON.stringify(b ?? null);
    const changed = new Map([
      ['fold_boundary', differs(now.fold_tasks_retained, published.fold_tasks_retained)],
      ['fold_when_cache_lost', (now.fold_when_cache_lost !== false) !== (published.fold_when_cache_lost !== false)],
      ...FIELDS.map(([key]) => [key, differs(now[key], published[key])]),
      ...['enabled', 'limit_minutes', ...KEEP_STATES.map(([key]) => key)].map((key) => ['keep_alive_' + key, differs(k[key], live[key])]),
    ]);
    for (const [key, on] of changed) _markDrafted(rows.get(key)?.row.querySelector('.ac-config-control, .cfr-field'), on);
  }
  refresh();
  tint();
  return {refresh: () => { refresh(); tint(); }, tint};
}

/** Per-row limits as config text: an underlined value is editable; a blank one is the
 * default the server computes for this model. On an agent, a Model Catalog model's blanks
 * show the catalog's values, and its ceiling is the most the agent may set. `catalog`: the
 * Model Catalog page itself, whose limits every agent that adds the model starts from. */
export function createRowCompaction(draft, {catalog = false} = {}) {
  const open = new Set();
  // Appends the Context section to an opened row's details (text models only), in place of
  // the row's own Context and Max output lines.
  function mount(body, row, save) {
    const model = () => draft.view()?.models?.[row.entry_id];
    if (!row.entry_id || !model()) return;
    body.querySelectorAll('.ac-model-meta-ctxline').forEach((line) => line.remove());
    const section = document.createElement('div');
    section.className = 'model-row-compaction';
    const title = document.createElement('div');
    title.className = 'model-row-compaction-title';
    title.textContent = 'Context';
    section.append(title);
    const stats = createConfigText(section, {label: 'Context for this model'});
    const current = (key) => row.compaction?.[key];
    const limits = () => model()?.limits;
    // The Model Catalog's value an agent row falls back to (none on the catalog page itself).
    const fromCatalog = (key) => model()?.catalog?.[key];
    const store = async (key, next) => {
      const before = row.compaction;
      const rest = {...(row.compaction || {})};
      if (next === undefined) delete rest[key]; else rest[key] = next;
      row.compaction = Object.keys(rest).length ? rest : null;
      try { await save(); } catch (error) { row.compaction = before; throw error; }
      stats.refresh();
    };
    // A number line: the row's value, else the default (the catalog's, when it sets one);
    // blank saves the default back.
    const numberLine = (key, label, tip, max, fallback, unit = '', inherited = () => fromCatalog(key) != null) => stats.add({label, tip,
      value: () => {
        const own = current(key), def = fallback();
        if (own != null) return tokens(own) + unit;
        // The catalog page leaves a value to each agent when the model's window is unknown.
        return def == null ? (catalog ? 'Not set' : 'Required') : tokens(def) + unit + (inherited() ? ' (catalog)' : ' (default)');
      },
      edit: {kind: 'number', current: () => current(key),
        placeholder: () => (fallback() == null ? '' : tokens(fallback()) + (inherited() ? ' (catalog)' : ' (default)')),
        onSave: (n) => {
          if (n !== undefined && (!Number.isSafeInteger(n) || n < 1 || n > max)) throw Error('Enter a whole number from 1 to ' + tokens(max) + ', or leave it blank for the default.');
          return store(key, n);
        }}});
    stats.add({label: 'Model limit', tip: 'The context window the provider publishes for this model: request and reply together.'
      + (catalog ? '' : ' For a Model Catalog model, the catalog\u2019s ceiling when it sets a lower one.'),
      value: () => (model()?.context_tokens ? tokens(model().context_tokens) : 'Unknown')});
    numberLine('output_tokens', 'Output reservation',
      'Room kept for the reply inside the ceiling; each call asks the provider for at most this much. '
      + (model()?.max_output_tokens ? 'The model allows up to ' + tokens(model().max_output_tokens) + '.' : ''),
      MAX_TOKENS, () => limits()?.output_tokens ?? draft.view()?.defaults?.output_tokens ?? 64000);
    numberLine('ceiling_tokens', 'Token ceiling', catalog
      ? 'The most one call may hold on any agent, request and reply together. It becomes this model\u2019s limit on every agent, which an agent may only lower.'
      : 'The most one call may ever hold, request and reply together. It replaces the model limit: the run stops to fold at 98% of the ceiling less the output reservation, so a call never passes it.',
      MAX_CEILING, () => limits()?.ceiling_tokens ?? model()?.context_tokens ?? null, '', () => false);
    numberLine('trigger_tokens', 'Summary trigger',
      'Request size at which older history is summarized in the background while the run keeps working.'
      + (catalog ? '' : ' A catalog model\u2019s trigger applies only while this row keeps the catalog\u2019s ceiling.'),
      MAX_TOKENS, () => limits()?.trigger_tokens ?? null, '', () => fromCatalog('trigger_tokens') != null && current('ceiling_tokens') == null);
    numberLine('cache_timeout_minutes', 'Cache timeout',
      'How long the provider keeps this model’s prompt cache. Blank uses the provider’s own value.',
      MAX_CACHE_MINUTES, () => fromCatalog('cache_timeout_minutes') || model()?.provider_cache_timeout_minutes || 60, ' min');
    // Who summarizes stays each agent's own choice, so the catalog page leaves it out.
    if (!catalog) stats.add({label: 'When the cache is warm',
      tip: 'Same model: this model summarizes its own chat while its cache is warm, reusing the cached request. Otherwise the Compaction model writes the summary.',
      value: () => (current('summarizer') === 'compaction' ? 'Compaction model' : 'Same model'),
      edit: {kind: 'select', options: [['self_within_cache', 'Same model'], ['compaction', 'Compaction model']],
        current: () => current('summarizer') || 'self_within_cache',
        onSave: (next) => store('summarizer', next === 'self_within_cache' ? undefined : next)}});
    const delRow = body.querySelector('.ac-saved-del-row');
    if (delRow) delRow.before(section); else body.append(section);
    open.add({section, stats});
  }
  // A new draft view moves the defaults (an output reservation change lowers them).
  function refresh() {
    for (const entry of open) {
      if (!entry.section.isConnected) open.delete(entry);
      else entry.stats.refresh();
    }
  }
  return {mount, refresh};
}
