'use strict';
// The agent Model page's save pill: each difference between the shared draft and the
// published setup, with its own undo, including each model's drafted details and each pending
// key (never its value). Save publishes the draft; Reset discards it.
import { mountSavePill } from '../../../components/save-pill/save-pill.js';
import { COMPACTION_TITLES } from './compaction.js';

const ROLE_TITLES = {standard: 'Modes default', system_default: 'System default', compaction: 'Compaction', session_naming: 'Session naming', run_status: 'Run status', decision: 'Critical tool guard', decision_default: 'Decision default', scout: 'Scout', helper: 'Helper',
  manager: 'Message review: text', review_decision: 'Message review: decision', voice: 'Voice', dictation: 'Dictation', image: 'Image generation'};
// Per-model roster settings, keyed by entry ID.
const PER_MODEL = [['efforts', 'effort'], ['aliases', 'aliases'], ['compaction', 'compaction limits']];
// Roster fields that are bookkeeping, not settings.
const ROSTER_SKIP = new Set(['entry_ids', 'roles', 'mode_models', 'revision', 'agent_id', 'owner_id', ...PER_MODEL.map(([key]) => key)]);
const same = (a, b) => JSON.stringify(a ?? null) === JSON.stringify(b ?? null);
const shown = (value) => value == null || value === '' ? 'default' : typeof value === 'object' ? 'custom' : String(value);
const keys = (a, b) => [...new Set([...Object.keys(a || {}), ...Object.keys(b || {})])];
// Entry detail fields, as the shelf names them.
const DETAIL_TITLES = {display_name: 'name', capabilities: 'capabilities', bridge_clients: 'computer', bridge_route: 'route'};
// Draft fields with their own lines above, not the generic "Setting changed" one.
const DRAFT_LISTED = new Set(['roster', 'compaction', 'entries', 'pending_keys']);

/** The draft's changes from `view.published`: [{label, next}], `next()` being the draft without
 * that change. `entry(id)` is the catalog record a drafted detail changes and
 * `modeName(id)` a chat mode's name. */
export function draftChanges(view, name, entry = () => null, modeName = (id) => id) {
  const draft = view?.draft, published = view?.published;
  if (!draft || !published) return [];
  const edit = (change) => () => { const next = structuredClone(draft); change(next.roster, next); return next; };
  const d = draft.roster || {}, p = published.roster || {};
  const ids = d.entry_ids || [], liveIds = p.entry_ids || [];
  const changes = [];
  for (const id of ids) if (!liveIds.includes(id)) changes.push({label: 'Added ' + name(id), next: edit((r) => {
    r.entry_ids = r.entry_ids.filter((x) => x !== id);
    for (const [key] of PER_MODEL) if (r[key]) delete r[key][id];
    for (const [role, value] of Object.entries(r.roles || {})) if (value?.entry_id === id) delete r.roles[role];
  })});
  for (const id of liveIds) if (!ids.includes(id)) changes.push({label: 'Removed ' + name(id), next: edit((r) => {
    r.entry_ids = [...r.entry_ids]; r.entry_ids.splice(Math.min(liveIds.indexOf(id), r.entry_ids.length), 0, id);
    for (const [key] of PER_MODEL) if (p[key]?.[id] !== undefined) (r[key] ||= {})[id] = structuredClone(p[key][id]);
  })});
  // Order of the models in both: the published order, keeping added models where they are.
  const kept = ids.filter((id) => liveIds.includes(id)), liveKept = liveIds.filter((id) => ids.includes(id));
  if (!same(kept, liveKept)) changes.push({label: 'Changed the model order', next: edit((r) => {
    const order = [...liveKept]; r.entry_ids = r.entry_ids.map((id) => liveKept.includes(id) ? order.shift() : id);
  })});
  for (const role of keys(d.roles, p.roles)) {
    const now = d.roles?.[role], before = p.roles?.[role];
    if (same(now, before)) continue;
    const title = ROLE_TITLES[role] || role;
    // An empty default is none; an empty slot uses a default model.
    const unset = role === 'standard' || role === 'system_default' || role === 'decision_default' ? 'none' : 'default model';
    const chosen = (value) => !value ? unset : value.entry_id ? name(value.entry_id) : 'none';
    const label = now?.entry_id !== before?.entry_id
      ? title + ' model: ' + chosen(before) + ' → ' + chosen(now)
      : title + ' role settings changed';
    changes.push({label, role, next: edit((r) => {
      r.roles = {...r.roles};
      if (before) { r.roles[role] = structuredClone(before); if (before.entry_id && !r.entry_ids.includes(before.entry_id)) r.entry_ids = [...r.entry_ids, before.entry_id]; }
      else delete r.roles[role];
    })});
  }
  for (const id of kept) for (const [key, word] of PER_MODEL) {
    const now = d[key]?.[id], before = p[key]?.[id];
    if (same(now, before)) continue;
    changes.push({label: name(id) + ' ' + word + ': ' + shown(before) + ' → ' + shown(now), next: edit((r) => {
      r[key] = {...r[key]};
      if (before === undefined) delete r[key][id]; else r[key][id] = structuredClone(before);
    })});
  }
  for (const mode of keys(d.mode_models, p.mode_models)) {
    const now = d.mode_models?.[mode], before = p.mode_models?.[mode];
    if (same(now, before)) continue;
    changes.push({label: modeName(mode) + ' mode model: ' + (before ? name(before) : 'Modes default') + ' → ' + (now ? name(now) : 'Modes default'), next: edit((r) => {
      r.mode_models = {...r.mode_models};
      if (before) { r.mode_models[mode] = before; if (!r.entry_ids.includes(before)) r.entry_ids = [...r.entry_ids, before]; }
      else delete r.mode_models[mode];
    })});
  }
  for (const key of keys(d, p)) if (!ROSTER_SKIP.has(key) && !same(d[key], p[key])) {
    changes.push({label: 'Model setting changed: ' + key, next: edit((r) => {
      if (p[key] === undefined) delete r[key]; else r[key] = structuredClone(p[key]);
    })});
  }
  const dc = draft.compaction || {}, pc = published.compaction || {};
  for (const key of keys(dc, pc)) if (!same(dc[key], pc[key])) {
    changes.push({label: (COMPACTION_TITLES[key] || key) + ': ' + shown(pc[key]) + ' → ' + shown(dc[key]), next: edit((r, next) => {
      next.compaction = {...next.compaction};
      if (pc[key] === undefined) delete next.compaction[key]; else next.compaction[key] = structuredClone(pc[key]);
    })});
  }
  for (const [id, detail] of Object.entries(draft.entries || {})) {
    const record = entry(id) || {};
    const fields = Object.keys(DETAIL_TITLES).filter((key) => !same(detail[key], record[key]));
    const others = [...(record.allowed_agents || [])].filter((agent) => agent !== draft.roster?.agent_id).length;
    changes.push({label: (record.display_name || id) + ': changed ' + (fields.map((key) => DETAIL_TITLES[key]).join(', ') || 'details')
      + (others ? ' (also used by ' + others + (others === 1 ? ' other agent)' : ' other agents)') : ''),
    next: edit((r, next) => { next.entries = {...next.entries}; delete next.entries[id]; })});
  }
  for (const key of keys(draft, published)) if (!DRAFT_LISTED.has(key) && !same(draft[key], published[key])) {
    changes.push({label: 'Setting changed: ' + key, next: edit((r, next) => {
      if (published[key] === undefined) delete next[key]; else next[key] = structuredClone(published[key]);
    })});
  }
  return changes;
}

/** The entry IDs of the models the draft changes (added, details, effort, aliases, limits, a
 * role moved to or from them, or a pending key), for the page's orange row tint. */
export function draftedEntries(view) {
  const draft = view?.draft, published = view?.published, ids = new Set();
  if (!draft || !published) return ids;
  const d = draft.roster || {}, p = published.roster || {};
  for (const id of d.entry_ids || []) if (!(p.entry_ids || []).includes(id)) ids.add(id);
  for (const id of Object.keys(draft.entries || {})) ids.add(id);
  for (const [key] of PER_MODEL) for (const id of keys(d[key], p[key])) if (!same(d[key]?.[id], p[key]?.[id])) ids.add(id);
  for (const role of keys(d.roles, p.roles)) if (!same(d.roles?.[role], p.roles?.[role])) {
    if (d.roles?.[role]?.entry_id) ids.add(d.roles[role].entry_id);
    if (p.roles?.[role]?.entry_id) ids.add(p.roles[role].entry_id);
  }
  for (const pending of view.pending_keys || []) for (const id of pending.entry_ids || []) ids.add(id);
  return ids;
}

/** Mounts the pill for the adapter's draft actions; `onChanged` reloads the page's setup and
 * `flush` sends an edit still waiting to be saved, so Save, Reset and undo include it. `modes`
 * (modes.js), `final` (final-response.js), `voice` (voice.js), `review` (review.js) and `levels`
 * ({changes, save, reset}, levels.js) join the chat modes, the final response, the voice settings,
 * message review and the models per member level to the same pill. `draft` is null for a manager
 * who may edit only the modes and those settings. */
export function mountDraftShelf(host, draft, {onChanged, flush = () => {}, modes = null, final = null, voice = null, review = null, levels = null}) {
  const modelChanges = () => draft ? draftChanges(draft.view(), draft.modelName, draft.entry, modes?.name) : [];
  const shelf = mountSavePill(host, {
    leavePrompt: 'This agent has unsaved changes. Model changes stay as a draft; changes to chat modes, the final response, voice settings, message review and member levels are lost. Leave the page?',
    onSave: async () => {
      await flush();
      // The modes first: a new mode's model joins the draft once the mode exists.
      await modes?.save();
      await final?.save();
      await voice?.save();
      if (modelChanges().length || draft?.view()?.pending_keys?.length) await draft.publish();
      await review?.save();
      await levels?.save();
      await onChanged();
      update();
    },
    onReset: async () => {
      await flush();
      await modes?.reset(); await final?.reset(); await voice?.reset(); await review?.reset(); await levels?.reset();
      await draft?.discard(); await onChanged(); update();
    },
  });
  function update() {
    const view = draft?.view();
    // The Voice card lists its own model change, with the voice it goes with.
    const changes = modelChanges().filter((change) => !voice || change.role !== 'voice').map((change) => ({label: change.label,
      undo: async () => { await draft.save(change.next()); await onChanged(); }}));
    for (const pending of view?.pending_keys || []) changes.push({
      label: 'API key replaced for ' + ((pending.entry_ids || []).map(draft.modelName).join(', ') || 'a model'),
      undo: async () => { await draft.dropKey(pending.connection_id); await onChanged(); }});
    changes.push(...(modes?.changes() || []), ...(final?.changes() || []), ...(voice?.changes() || []), ...(review?.changes() || []), ...(levels?.changes() || []));
    const problems = [];
    if (view?.stale) problems.push('The published models changed since this draft started. Reset and start again.');
    for (const problem of view?.problems || []) problems.push(problem.message);
    problems.push(...(modes?.problems() || []), ...(review?.problems() || []));
    shelf.set({changes, problems});
  }
  update();
  return {update, setLevel: shelf.setLevel, destroy: shelf.destroy};
}
