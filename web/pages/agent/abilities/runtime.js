// "Tool settings and runtime" card on the abilities page: per-level step, time and attempt limits, retry
// rules and the repeat and tool guards, as the shared config rows. Empty fields use the built-in default
// shown as placeholder. On the Abilities page it also holds the agent-wide tool result rows (tool-results.js)
// and the attachment limits (the agent's chat settings), which wait in the page's draft.
import { createConfigList, createTextRow, createToggleRow } from '../../../components/config-rows/config-rows.js';
import { addToolResultRows } from './tool-results.js';

const NUMBERS = [
  { key: 'max_steps', label: 'Steps per run', placeholder: 'No limit', min: 1 },
  { key: 'max_run_seconds', label: 'Run time (seconds)', placeholder: 'No limit', min: 1 },
  { key: 'max_attempts', label: 'Attempts per step', placeholder: '3', min: 1, max: 10 },
];
const RETRIES = [
  { key: 'same_model_retries', label: 'Same-model retries', placeholder: '2', min: 0, max: 5 },
];
const GUARDS = [
  { key: 'repeat_guard', label: 'Repeat guard', hint: 'Off: repeated calls run with a warning.' },
  { key: 'critical_guard', label: 'Tool guard', hint: 'Off: risky calls run; the verdict is logged.' },
];
// The agent's own limits on what a chat may attach (chat-config chat_limits.attachments), up to the app's.
const ATTACHMENTS = [
  { key: 'max_file_size_mb', label: 'Largest attachment (MB)' },
  { key: 'max_per_message', label: 'Files per message' },
];

function el(tag, className, text) {
  const node = document.createElement(tag);
  if (className) node.className = className;
  if (text != null) node.textContent = text;
  return node;
}

/** What the levels above `levelId` make of guard `key`: {on, name} of the level that decides, or
 *  {on: true} by default. As on the server, a level that says on wins, below it too. */
export function guardAbove(ladder, levelId, key) {
  const { order = [], levels = {} } = ladder || {};
  const above = order.slice(0, Math.max(0, order.indexOf(levelId))).map(id => levels[id]).filter(Boolean);
  for (const on of [true, false]) {
    const decides = above.find(level => level.runtime?.[key] === on);
    if (decides) return { on, name: decides.name || decides.id };
  }
  return { on: true };
}

// A runtime row: marked by the page's draft as a whole row, its control named after the setting.
function draftRow(made, key) {
  Object.assign(made.row.dataset, { draftKey: 'runtime/' + key, draftFit: 'row' });
  made.control.name = key;
  return made;
}

/** A number row; returns its reader, null when empty. */
function numberRow(list, spec, value) {
  const { control } = draftRow(createTextRow(list, { title: spec.label, placeholder: spec.placeholder, short: true }), spec.key);
  control.type = 'number';
  control.min = spec.min;
  if (spec.max) control.max = spec.max;
  control.value = value ?? '';
  return () => (control.value === '' ? null : Number(control.value));
}

// An attachment limit: the agent's own value, or empty for the app's. It is the same on every level and goes
// to the chat settings' draft, not to the level.
function attachmentRow(list, { key, label }, chat) {
  const own = chat.own(key);
  const most = own === null ? chat.effective(key) ?? 'No limit' : 'App’s limit';
  const { row, control } = createTextRow(list, { title: label, placeholder: String(most), short: true,
    value: own === null ? '' : String(own), hint: 'The same on every level, up to the app’s own limit.' });
  Object.assign(row.dataset, { draftKey: 'chat/' + key, draftFit: 'row' });
  control.name = key;
  Object.assign(control, { type: 'number', min: 1, step: 1 });
  control.addEventListener('change', event => {
    event.stopPropagation();
    const value = Math.floor(Number(control.value));
    control.value = value >= 1 ? value : '';
    chat.set(key, value >= 1 ? value : null);
  });
}

// Builds the Runtime card for one capability level; save writes the level through the
// capability-levels route and offers to carry a raise down to lower levels that kept the old value.
// `chat` (agent-models/chat-settings.js) and `results` (tool-results.js) add their rows when given.
export function buildRuntimeCard({ data, levelId, scope, request, drafting = false, chat = null, results = null }) {
  const card = el('section', 'card ab-card v3-runtime-card');
  card.append(el('h2', 'card-title', 'Tool settings and runtime'));
  card.append(el('p', 'card-hint', 'Limits and guards for this level. Lower levels follow reductions; raises stay here unless you update them. The agent owner\'s plan can also limit steps and run time; the stricter applies. Run time does not count time waiting for a person, and continuing a run starts new steps and time.'));
  const runtime = data.capability_levels?.levels?.[levelId]?.runtime || {};
  const backup = runtime.model_backup || {};
  const list = createConfigList(card, { label: 'Tool settings and runtime' });
  const readers = {};
  for (const spec of NUMBERS) readers[spec.key] = numberRow(list, spec, runtime[spec.key]);
  const backupReaders = {};
  for (const spec of RETRIES) backupReaders[spec.key] = numberRow(list, spec, backup[spec.key]);
  const { control: delayInput } = draftRow(createTextRow(list, { title: 'Retry delays (seconds, up to 120 each)', placeholder: '2, 8',
    short: true, value: (backup.retry_delays_seconds || []).join(', ') }), 'retry_delays_seconds');
  const guards = {};
  for (const spec of GUARDS) {
    const own = runtime[spec.key];
    const above = guardAbove(data.capability_levels, levelId, spec.key);
    const fixed = Boolean(above.name) && above.on;
    const hint = !above.name ? spec.hint : fixed ? `Kept on by the ${above.name} level.`
      : `The ${above.name} level switched it off. Switch it on to keep it on for this level.`;
    const { control: box } = draftRow(createToggleRow(list, { title: spec.label, hint, value: fixed || (own ?? above.on), disabled: fixed }), spec.key);
    // Only a choice of this level's own is saved, not what it takes over from above.
    guards[spec.key] = () => (fixed || box.checked === own ? own : box.checked === above.on ? undefined : box.checked);
  }
  if (results) addToolResultRows(list, results);
  if (chat) for (const spec of ATTACHMENTS) attachmentRow(list, spec, chat);
  const saveButton = el('button', 'btn btn-sm', 'Save runtime');
  saveButton.type = 'button';
  const notice = el('div', 'v3-runtime-notice');
  notice.setAttribute('role', 'status');
  const foot = el('div', 'v3-runtime-foot');
  foot.append(saveButton, notice);
  card.append(foot);

  const collect = () => {
    const next = {};
    for (const [key, read] of Object.entries(readers)) if (read() !== null) next[key] = read();
    for (const [key, read] of Object.entries(guards)) if (read() !== undefined) next[key] = read(); else if (runtime[key] === true) next[key] = true;
    const model = {};
    for (const [key, read] of Object.entries(backupReaders)) if (read() !== null) model[key] = read();
    const list = delayInput.value.split(',').map(item => item.trim()).filter(Boolean).map(Number);
    if (list.length) model.retry_delays_seconds = list;
    if (Object.keys(model).length) next.model_backup = model;
    return next;
  };
  const put = async (id, level) => {
    const saved = await request(scope + '/capability-levels/' + encodeURIComponent(id), 'PUT',
      { expected_revision: data.capability_levels.revision, level });
    data.capability_levels = saved.capability_levels;
    return saved;
  };
  saveButton.onclick = async () => {
    notice.replaceChildren();
    saveButton.disabled = true;
    try {
      const level = structuredClone(data.capability_levels.levels[levelId]);
      level.runtime = collect();
      const saved = await put(levelId, level);
      const kept = saved.kept_lower || [];
      if (!kept.length) { notice.textContent = 'Saved.'; return; }
      const names = [...new Set(kept.map(item => item.level))];
      notice.append(el('p', null, 'Saved. Lower levels kept their stricter value: ' + names.join(', ') + '.'));
      const update = el('button', 'btn btn-sm', 'Update lower levels');
      update.type = 'button';
      update.onclick = async () => {
        update.disabled = true;
        try {
          const source = data.capability_levels.levels[levelId].runtime || {};
          for (const name of names) {
            const lower = structuredClone(data.capability_levels.levels[name]);
            lower.runtime ||= {};
            for (const { key } of kept.filter(item => item.level === name)) {
              const field = key.replace(/^runtime\./, '');
              if (source[field] === undefined) delete lower.runtime[field];
              else lower.runtime[field] = structuredClone(source[field]);
            }
            await put(name, lower);
          }
          notice.textContent = 'Lower levels updated.';
        } catch (error) {
          notice.textContent = 'Could not update lower levels: ' + (error.message || 'unknown error');
          update.disabled = false;
        }
      };
      notice.append(update);
    } catch (error) {
      notice.textContent = 'Could not save: ' + (error.status === 409
        ? 'settings changed elsewhere. Reload and try again.' : error.message || 'unknown error');
    } finally {
      saveButton.disabled = false;
    }
  };
  // On the Abilities page each change joins the page's draft, which its save pill saves.
  if (drafting) {
    saveButton.hidden = true;
    card.addEventListener('change', async () => {
      notice.textContent = '';
      const level = structuredClone(data.capability_levels.levels[levelId]);
      level.runtime = collect();
      try { await put(levelId, level); } catch (error) { notice.textContent = 'Could not change: ' + error.message; }
    });
  }
  return card;
}
