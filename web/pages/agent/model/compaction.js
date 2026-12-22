'use strict';
// Context compaction on the agent Model page: each model row's own limits (the agent-wide
// settings are the slider card, compaction-slider.js). Everything here edits the shared model draft; the server's draft view
// (GET /models/agents/{id}/model-draft) supplies the app defaults, each text model's window
// and its default limits.
import {createConfigText} from '../../../components/config-text/config-text.js';

const MAX_TOKENS = 1000000;
const MAX_CEILING = 10000000;
const MIN_CEILING = 32768;
// Where a model's limit comes from (the server's `context_source`).
const SOURCES = {reported: ' (reported by the provider)', public: ' (models.dev)', file: ' (app file)', catalog: ' (catalog)'};
const MAX_CACHE_MINUTES = 1440;
const tokens = (n) => Number(n).toLocaleString();

/** Titles of the agent-wide settings (the slider card, compaction-slider.js), for the save
 *  shelf's change list. */
export const COMPACTION_TITLES = {trigger_percent: 'Summary trigger', ceiling_tokens: 'Token ceiling',
  output_tokens: 'Output reservation', tail_percent: 'Verbatim tail', tail_floor_tokens: 'Verbatim tail fallback',
  summary_tokens: 'Individual summary block target', max_summary_tokens: 'Individual summary block maximum',
  summary_reserve_tokens: 'Summary reserve', merge_percent: 'Total summary allowance',
  merge_floor_tokens: 'Total summary allowance fallback', min_fold_tokens: 'Minimum fold',
  fold_when_cache_lost: 'Fold when the cache is lost', keep_alive: 'Cache keep-alive'};

/** Per-row limits as config text: an underlined value is editable; a blank one is the
 * default the server computes for this model. On an agent, a Model Catalog model's blanks
 * show the catalog's values, and its ceiling is the most the agent may set. The max ceiling is
 * automatic until someone sets one, and may go up to the model's full limit. `catalog`: the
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
    const full = () => model()?.full_context_tokens;
    stats.add({label: 'Model limit', tip: 'The most this model can hold, request and reply together, and where that number comes from.'
      + (catalog ? '' : ' For a Model Catalog model, the ceiling set there.'),
      value: () => (full() ? tokens(full()) + (SOURCES[model().context_source] || '') : 'Unknown')});
    const automatic = () => {
      const n = model()?.context_tokens;
      if (n == null) return 'Unknown';
      if (model().context_source === 'catalog') return tokens(n) + ' (catalog)';
      if (!full()) return tokens(n) + ' (automatic, assumed)';
      const below = Math.round((1 - n / full()) * 100);
      return tokens(n) + (below > 0 ? ' (automatic, ' + below + '% below ' + tokens(full()) + ')' : ' (automatic)');
    };
    const agentCeiling = () => (catalog ? null : draft.view()?.draft?.compaction?.ceiling_tokens);
    stats.add({label: 'Max ceiling', tip: 'The most one call may hold on this model, request and reply together. Blank is automatic and follows the model\u2019s limit; '
      + (catalog ? 'a number here becomes the limit on every agent, which an agent may only lower.' : 'the Compaction card\u2019s token ceiling still applies when it is lower.'),
      value: () => {
        const own = current('ceiling_tokens'), most = own == null ? model()?.context_tokens : Math.min(own, full() || Infinity);
        const text = own == null ? automatic() : tokens(own) + ' (set here' + (most < own ? ', held at ' + tokens(most) : '') + ')';
        return text + (agentCeiling() != null && agentCeiling() < most ? ' \u00b7 agent ceiling ' + tokens(agentCeiling()) + ' applies' : '');
      },
      edit: {kind: 'number', current: () => current('ceiling_tokens'), placeholder: automatic,
        onSave: (n) => {
          const most = full() || MAX_CEILING;
          if (n !== undefined && (!Number.isSafeInteger(n) || n < MIN_CEILING || n > most)) throw Error('Enter a whole number from ' + tokens(MIN_CEILING) + ' to ' + tokens(most) + ', or leave it blank for automatic.');
          return store('ceiling_tokens', n);
        }}});
    // On an agent the output reservation is set once in the Compaction card; a row only shows
    // what it comes to on this model.
    if (catalog) {
      numberLine('output_tokens', 'Output reservation',
        'Room kept for the reply inside the ceiling; each call asks the provider for at most this much. '
        + (model()?.max_output_tokens ? 'The model allows up to ' + tokens(model().max_output_tokens) + '.' : ''),
        MAX_TOKENS, () => limits()?.output_tokens ?? draft.view()?.defaults?.output_tokens ?? 64000);
    } else {
      stats.add({label: 'Output reservation', tip: 'The agent\u2019s output reservation from the Compaction card, held at this model\u2019s maximum output when that is lower.',
        value: () => { const o = limits()?.output_tokens; return o == null ? 'Unknown' : tokens(o) + (model()?.max_output_tokens && o === model().max_output_tokens ? ' (model maximum)' : ''); }});
    }
    numberLine('trigger_tokens', 'Summary trigger',
      'Request size at which older history is summarized in the background while the run keeps working.'
      + (catalog ? '' : ' Blank is the Compaction card\u2019s Summary trigger share of this model\u2019s ceiling, never past its fold point.'),
      MAX_TOKENS, () => limits()?.trigger_tokens ?? null, '', () => fromCatalog('trigger_tokens') != null);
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
