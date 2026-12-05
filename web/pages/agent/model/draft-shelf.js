'use strict';
// The agent Model page's save shelf: each difference between the shared draft and the
// published setup, with its own undo. Save publishes the draft; Reset discards it.
import { mountSaveShelf } from '../../../components/save-shelf/save-shelf.js';
import { COMPACTION_TITLES } from './compaction.js';

const ROLE_TITLES = {standard: 'Text', decision: 'Decision', vision: 'Vision', image: 'Image', system: 'System',
  compaction: 'Compaction', voice: 'Voice', dictation: 'Dictation'};
// Per-model roster settings, keyed by entry ID.
const PER_MODEL = [['efforts', 'effort'], ['aliases', 'aliases'], ['compaction', 'compaction limits']];
// Roster fields that are bookkeeping, not settings.
const ROSTER_SKIP = new Set(['entry_ids', 'roles', 'revision', 'agent_id', 'owner_id', ...PER_MODEL.map(([key]) => key)]);
const same = (a, b) => JSON.stringify(a ?? null) === JSON.stringify(b ?? null);
const shown = (value) => value == null || value === '' ? 'default' : typeof value === 'object' ? 'custom' : String(value);
const keys = (a, b) => [...new Set([...Object.keys(a || {}), ...Object.keys(b || {})])];

/** The draft's changes from `view.published`: [{label, next}], `next()` being the draft without that change. */
export function draftChanges(view, name) {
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
    const label = now?.entry_id !== before?.entry_id
      ? title + ' model: ' + (before ? name(before.entry_id) : 'none') + ' → ' + (now ? name(now.entry_id) : 'none')
      : title + ' role settings changed';
    changes.push({label, next: edit((r) => {
      r.roles = {...r.roles};
      if (before) { r.roles[role] = structuredClone(before); if (!r.entry_ids.includes(before.entry_id)) r.entry_ids = [...r.entry_ids, before.entry_id]; }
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
  for (const key of keys(draft, published)) if (key !== 'roster' && key !== 'compaction' && !same(draft[key], published[key])) {
    changes.push({label: 'Setting changed: ' + key, next: edit((r, next) => {
      if (published[key] === undefined) delete next[key]; else next[key] = structuredClone(published[key]);
    })});
  }
  return changes;
}

/** Mounts the shelf for the adapter's draft actions; `onChanged` reloads the page's setup. */
export function mountDraftShelf(host, draft, {onSaved, onChanged}) {
  const shelf = mountSaveShelf(host, {
    leavePrompt: 'This agent has unsaved model changes. They stay as a draft. Leave the page?',
    onSave: async () => { await draft.publish(); await onChanged(); onSaved?.(); },
    onReset: async () => { await draft.discard(); await onChanged(); },
  });
  function update() {
    const view = draft.view();
    const changes = draftChanges(view, draft.modelName).map((change) => ({label: change.label,
      undo: async () => { await draft.save(change.next()); await onChanged(); }}));
    const problems = [];
    if (view?.stale) problems.push('The published models changed since this draft started. Reset and start again.');
    for (const problem of view?.problems || []) problems.push(problem.message);
    shelf.set({changes, problems});
  }
  update();
  return {update, destroy: shelf.destroy};
}
