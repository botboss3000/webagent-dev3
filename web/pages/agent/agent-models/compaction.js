'use strict';
// Context compaction of single models: each one's own limits, on an agent and in the Model Catalog (an agent's
// general settings are the slider card, compaction-slider.js). On an agent it edits the shared model draft; the server's draft view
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
  fold_when_cache_lost: 'Fold when the cache is lost', keep_alive: 'Keep-alive'};

const LIMIT_NAMES = {ceiling_tokens: 'Max ceiling', output_tokens: 'Output reservation', trigger_tokens: 'Summary trigger', cache_timeout_minutes: 'Cache timeout'};
const fails = (from, most, blank) => Error('Enter a whole number from ' + tokens(from) + ' to ' + tokens(most) + ', or leave it blank for ' + blank + '.');

/** One limit of its own (`key`) of the model in `row`, on an agent or, with `catalog`, on the Model Catalog
 * page: {name, current, placeholder, save(n)}. `current` is null while the default applies, which the
 * placeholder shows; saving undefined goes back to it, and a number that doesn't fit is refused by
 * throwing. `save` persists the row. */
export function rowLimit(draft, row, key, save, {catalog = false} = {}) {
  const view = draft.view() || {}, model = view.models?.[row.entry_id] || {};
  const full = model.full_context_tokens, ceiling = key === 'ceiling_tokens', minutes = key === 'cache_timeout_minutes';
  const from = ceiling ? MIN_CEILING : 1, most = ceiling ? full || MAX_CEILING : minutes ? MAX_CACHE_MINUTES : MAX_TOKENS;
  // The Model Catalog's value an agent's row falls back to (none on the catalog page itself).
  const inherited = model.catalog?.[key] != null;
  const fallback = ceiling ? model.context_tokens
    : minutes ? model.catalog?.[key] || model.provider_cache_timeout_minutes || 60
      : key === 'output_tokens' ? model.limits?.output_tokens ?? view.defaults?.output_tokens ?? 64000 : model.limits?.trigger_tokens ?? null;
  return {
    name: LIMIT_NAMES[key],
    current: row.compaction?.[key] ?? null,
    fallback,
    placeholder: fallback == null ? '' : tokens(fallback) + (ceiling ? model.context_source === 'catalog' ? ' (catalog)' : ' (automatic)' : inherited && !catalog ? ' (catalog)' : ' (default)'),
    save: (n) => {
      if (n !== undefined && (!Number.isSafeInteger(n) || n < from || n > most)) throw fails(from, most, ceiling ? 'automatic' : 'the default');
      return saveRowValue(row, key, n, save);
    },
  };
}
/** Saves one of the row's own compaction values; undefined goes back to the default. */
export async function saveRowValue(row, key, next, save) {
  const before = row.compaction, rest = {...(row.compaction || {})};
  if (next === undefined) delete rest[key]; else rest[key] = next;
  row.compaction = Object.keys(rest).length ? rest : null;
  try { await save(); } catch (error) { row.compaction = before; throw error; }
}

/** The Model Catalog page's limits per model as config text, in an opened row's details: an underlined
 * value is editable; a blank one is the default the server computes for the model. The max ceiling is
 * automatic until someone sets one, and may go up to the model's full limit. Every agent that adds the
 * model starts from these; on an agent they are columns of its model table (table-columns.js). */
export function createCatalogLimits(draft) {
  const open = new Set();
  // Appends the Context section (text models only), in place of the row's own Context and Max output lines.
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
    const limit = (key) => rowLimit(draft, row, key, save, {catalog: true});
    const add = (key, tip, value) => stats.add({label: LIMIT_NAMES[key], tip, value,
      edit: {kind: 'number', current: () => limit(key).current, placeholder: () => limit(key).placeholder,
        onSave: async (n) => { await limit(key).save(n); stats.refresh(); }}});
    // The catalog page leaves a value to each agent when the model's window is unknown.
    const number = (key, unit = '') => () => { const {current, fallback} = limit(key); return current != null ? tokens(current) + unit : fallback == null ? 'Not set' : tokens(fallback) + unit + ' (default)'; };
    const full = () => model()?.full_context_tokens;
    stats.add({label: 'Model limit', tip: 'The most this model can hold, request and reply together, and where that number comes from.',
      value: () => (full() ? tokens(full()) + (SOURCES[model().context_source] || '') : 'Unknown')});
    const automatic = () => {
      const n = model()?.context_tokens;
      if (n == null) return 'Unknown';
      if (model().context_source === 'catalog') return tokens(n) + ' (catalog)';
      if (!full()) return tokens(n) + ' (automatic, assumed)';
      const below = Math.round((1 - n / full()) * 100);
      return tokens(n) + (below > 0 ? ' (automatic, ' + below + '% below ' + tokens(full()) + ')' : ' (automatic)');
    };
    add('ceiling_tokens', 'The most one call may hold on this model, request and reply together. Blank is automatic and follows the model\u2019s limit; a number here becomes the limit on every agent, which an agent may only lower.',
      () => {
        const own = limit('ceiling_tokens').current;
        if (own == null) return automatic();
        return tokens(own) + ' (set here' + (full() && full() < own ? ', held at ' + tokens(full()) : '') + ')';
      });
    add('output_tokens', 'Room kept for the reply inside the ceiling; each call asks the provider for at most this much. '
      + (model()?.max_output_tokens ? 'The model allows up to ' + tokens(model().max_output_tokens) + '.' : ''), number('output_tokens'));
    add('trigger_tokens', 'Request size at which older history is summarized in the background while the run keeps working.', number('trigger_tokens'));
    add('cache_timeout_minutes', 'How long the provider keeps this model\u2019s prompt cache. Blank uses the provider\u2019s own value.', number('cache_timeout_minutes', ' min'));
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
