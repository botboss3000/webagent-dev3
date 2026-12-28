// Runtime card on the abilities page: per-level step, time and attempt limits, retry rules
// and the repeat and tool guards. Empty fields use the built-in default shown as placeholder.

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

function numberField(spec, value) {
  const label = el('label', 'v3-runtime-field');
  label.dataset.draftKey = 'runtime/' + spec.key;
  label.append(el('span', null, spec.label));
  const input = el('input', 'ac-input');
  input.type = 'number';
  input.name = spec.key;
  input.min = spec.min;
  if (spec.max) input.max = spec.max;
  input.placeholder = spec.placeholder;
  input.value = value ?? '';
  label.append(input);
  return [label, () => (input.value === '' ? null : Number(input.value))];
}

// Builds the Runtime card for one capability level; save writes the level through the
// capability-levels route and offers to carry a raise down to lower levels that kept the old value.
// `changed()` runs after a drafted change, for what else on the page follows these settings.
export function buildRuntimeCard({ data, levelId, scope, request, drafting = false, changed = () => {} }) {
  const card = el('section', 'card ab-card v3-runtime-card');
  card.append(el('h2', 'card-title', 'Runtime'));
  card.append(el('p', 'card-hint', 'Limits and guards for this level. Lower levels follow reductions; raises stay here unless you update them. The agent owner\'s plan can also limit steps and run time; the stricter applies. Run time does not count time waiting for a person, and continuing a run starts new steps and time.'));
  const runtime = data.capability_levels?.levels?.[levelId]?.runtime || {};
  const backup = runtime.model_backup || {};
  const readers = {};
  for (const spec of NUMBERS) {
    const [field, read] = numberField(spec, runtime[spec.key]);
    readers[spec.key] = read;
    card.append(field);
  }
  const backupReaders = {};
  for (const spec of RETRIES) {
    const [field, read] = numberField(spec, backup[spec.key]);
    backupReaders[spec.key] = read;
    card.append(field);
  }
  const delays = el('label', 'v3-runtime-field');
  delays.dataset.draftKey = 'runtime/retry_delays_seconds';
  delays.append(el('span', null, 'Retry delays (seconds, up to 120 each)'));
  const delayInput = el('input', 'ac-input');
  delayInput.name = 'retry_delays_seconds';
  delayInput.placeholder = '2, 8';
  delayInput.value = (backup.retry_delays_seconds || []).join(', ');
  delays.append(delayInput);
  card.append(delays);
  const guards = {};
  for (const spec of GUARDS) {
    const label = el('label', 'v3-runtime-guard');
    label.dataset.draftKey = 'runtime/' + spec.key;
    const box = el('input');
    box.type = 'checkbox';
    box.name = spec.key;
    const own = runtime[spec.key];
    const above = guardAbove(data.capability_levels, levelId, spec.key);
    const fixed = Boolean(above.name) && above.on;
    box.checked = fixed || (own ?? above.on);
    box.disabled = fixed;
    const hint = !above.name ? spec.hint : fixed ? `Kept on by the ${above.name} level.`
      : `The ${above.name} level switched it off. Tick it to keep it on for this level.`;
    label.append(box, el('span', null, spec.label), el('small', null, hint));
    // Only a choice of this level's own is saved, not what it takes over from above.
    guards[spec.key] = () => (fixed || box.checked === own ? own : box.checked === above.on ? undefined : box.checked);
    card.append(label);
  }
  const saveButton = el('button', 'btn btn-sm', 'Save runtime');
  saveButton.type = 'button';
  const notice = el('div', 'v3-runtime-notice');
  notice.setAttribute('role', 'status');
  card.append(saveButton, notice);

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
      try { await put(levelId, level); changed(); } catch (error) { notice.textContent = 'Could not change: ' + error.message; }
    });
  }
  return card;
}
